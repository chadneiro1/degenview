//! The access token: `POST /auth/accesstokenrequest` with the login answers
//! `{"accessToken":…,"mdAccessToken":…,"expirationTime":"2026-12-20T15:40:30.056Z",…}`, and
//! `GET /auth/renewAccessToken` with the token answers the same, later. The REST API takes
//! `accessToken`; the market data socket takes `mdAccessToken`.
//!
//! An account has two sessions at most, and a third sign-in closes the oldest (the user's own
//! Tradovate window among them), so one token is kept and renewed for as long as the app runs, a
//! quarter of an hour before it runs out, and only asked for again when it has.
//!
//! A sign-in Tradovate wants slowed down answers 200 with `p-ticket` and `p-time` (seconds): the
//! next attempt waits that long and sends the ticket back. With `p-captcha` it wants a captcha
//! solved, which an app cannot do; the user signs in on Tradovate's site and tries later.

use crate::error::{ErrorKind, ProviderError};
use crate::ports::clock::Clock;
use crate::ports::credentials::Credentials;
use crate::ports::http::{Answer, Http, Request};
use degenview_market_core::DataSource;
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::lock::lock;
use degenview_market_core::market::tradovate::{TradovateCredentials, TradovateEnvironment};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// How long before it runs out a token is renewed: Tradovate's advice.
const RENEW_BEFORE_MS: i64 = 15 * 60_000;

/// What the app calls itself to Tradovate, which shows it to the account holder.
const APP_ID: &str = "DegenView";

/// The REST API of an environment.
pub(super) fn base_url(environment: TradovateEnvironment) -> &'static str {
    match environment {
        TradovateEnvironment::Live => "https://live.tradovateapi.com/v1",
        TradovateEnvironment::Demo => "https://demo.tradovateapi.com/v1",
    }
}

/// A signed-in session.
#[derive(Clone)]
pub(super) struct Token {
    /// For the REST API.
    pub access: String,
    /// For the market data socket.
    pub md: String,
    pub environment: TradovateEnvironment,
    expires_ms: i64,
    /// The login it was signed in with: a token outlives no change to it.
    login: String,
}

/// A wait Tradovate asked for, and the ticket the next sign-in sends back.
struct Penalty {
    ticket: String,
    until_ms: i64,
}

#[derive(Default)]
struct State {
    token: Option<Token>,
    penalty: Option<Penalty>,
}

pub(super) struct Auth {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    state: Mutex<State>,
}

/// What names a login, so a token is dropped when any part of it changes.
fn login_key(login: &TradovateCredentials) -> String {
    format!(
        "{:?}\n{}\n{}\n{}",
        login.environment, login.username, login.cid, login.password
    )
}

impl Auth {
    pub(super) fn new(
        http: Arc<dyn Http>,
        clock: Arc<dyn Clock>,
        credentials: Arc<dyn Credentials>,
    ) -> Self {
        Self {
            http,
            clock,
            credentials,
            state: Mutex::default(),
        }
    }

    /// A token good for a quarter of an hour at least: the one held, renewed when it is due, or a
    /// new sign-in. One sign-in at a time: the lock is held across it, so two charts opening
    /// together do not use up the account's two sessions.
    pub(super) fn token(&self) -> Result<Token, ProviderError> {
        let login = self
            .credentials
            .tradovate()
            .ok_or_else(|| ProviderError::new(DataSource::Tradovate, ErrorKind::MissingKey))?;
        self.token_for(&login)
    }

    /// A token for `login`, saved or not. It is the one held for the saved login when `login` is
    /// that, and it is kept as the one held, so a login tested and then saved signs in once.
    pub(super) fn token_for(&self, login: &TradovateCredentials) -> Result<Token, ProviderError> {
        let key = login_key(login);
        let now_ms = self.clock.now_ms();
        let mut state = lock(&self.state);
        let held = state.token.take().filter(|token| token.login == key);
        if let Some(token) = held {
            if token.expires_ms - now_ms > RENEW_BEFORE_MS {
                state.token = Some(token.clone());
                return Ok(token);
            }
            if token.expires_ms > now_ms
                && let Ok(renewed) = self.renew(&token)
            {
                state.token = Some(renewed.clone());
                return Ok(renewed);
            }
        }
        if let Some(penalty) = &state.penalty
            && penalty.until_ms > now_ms
        {
            return Err(ProviderError::new(
                DataSource::Tradovate,
                ErrorKind::RateLimited,
            ));
        }
        let ticket = state.penalty.take().map(|penalty| penalty.ticket);
        match self.sign_in(login, ticket.as_deref())? {
            SignedIn::Token(token) => {
                state.token = Some(token.clone());
                Ok(token)
            }
            SignedIn::Wait { ticket, seconds } => {
                state.penalty = Some(Penalty {
                    ticket,
                    until_ms: now_ms + seconds * 1_000,
                });
                Err(ProviderError::new(
                    DataSource::Tradovate,
                    ErrorKind::RateLimited,
                ))
            }
        }
    }

    /// Whether a login is saved, right or wrong.
    pub(super) fn has_login(&self) -> bool {
        self.credentials.tradovate().is_some()
    }

    /// Forgets the token held: Tradovate refused it.
    pub(super) fn forget(&self) {
        lock(&self.state).token = None;
    }

    fn sign_in(
        &self,
        login: &TradovateCredentials,
        ticket: Option<&str>,
    ) -> Result<SignedIn, ProviderError> {
        let url = format!("{}/auth/accesstokenrequest", base_url(login.environment));
        let mut body = json!({
            "name": login.username,
            "password": login.password,
            "appId": APP_ID,
            "appVersion": env!("CARGO_PKG_VERSION"),
            "deviceId": login.device_id,
            "cid": cid(&login.cid),
            "sec": login.secret,
        });
        if let Some(ticket) = ticket {
            body["p-ticket"] = Value::from(ticket);
        }
        let answer = self
            .http
            .post_json(&Request::get(&url), &body.to_string())
            .map_err(|error| ProviderError::http(DataSource::Tradovate, error))?;
        read_sign_in(&answer, login)
    }

    fn renew(&self, token: &Token) -> Result<Token, ProviderError> {
        let url = format!("{}/auth/renewAccessToken", base_url(token.environment));
        let bearer = format!("Bearer {}", token.access);
        let answer = self
            .http
            .get_raw(&Request::get(&url).headers(&[("Authorization", bearer.as_str())]))
            .map_err(|error| ProviderError::http(DataSource::Tradovate, error))?;
        let value = body_of(&answer)?;
        let mut renewed = read_token(&value, token.environment, token.login.clone())?;
        // The renewal of a REST token may leave the socket's as it was.
        if renewed.md.is_empty() {
            renewed.md.clone_from(&token.md);
        }
        Ok(renewed)
    }
}

/// The API key's id: a number in Tradovate's examples, so sent as one where it is one.
fn cid(text: &str) -> Value {
    let text = text.trim();
    text.parse::<u64>()
        .map_or_else(|_| Value::from(text), Value::from)
}

enum SignedIn {
    Token(Token),
    /// Tradovate wants the next attempt `seconds` later, with `ticket`.
    Wait {
        ticket: String,
        seconds: i64,
    },
}

/// What a status other than 200 means, else the body as JSON.
fn body_of(answer: &Answer) -> Result<Value, ProviderError> {
    let kind = match answer.status {
        200 => {
            return serde_json::from_str(&answer.body)
                .map_err(|error| ProviderError::malformed(DataSource::Tradovate, error));
        }
        401 | 403 => ErrorKind::Unauthorized,
        429 => ErrorKind::RateLimited,
        status => ErrorKind::Transport(crate::ports::http::Error::Status(status)),
    };
    Err(ProviderError::new(DataSource::Tradovate, kind))
}

fn read_sign_in(answer: &Answer, login: &TradovateCredentials) -> Result<SignedIn, ProviderError> {
    let value = body_of(answer)?;
    // An account whose two-factor check is a passkey is asked for it here, in place of a token:
    // `{"mfa": {"h": …, "webAuthnEnabled": true, …}}`, undocumented. Approving the device by
    // email does not spare it.
    if value.get("mfa").is_some_and(Value::is_object) {
        return Err(ProviderError::new(
            DataSource::Tradovate,
            ErrorKind::SecondFactor,
        ));
    }
    if let Some(ticket) = value.get("p-ticket").and_then(Value::as_str) {
        if value.get("p-captcha").and_then(Value::as_bool) == Some(true) {
            // Only a person can go on, on Tradovate's own site.
            return Err(ProviderError::new(
                DataSource::Tradovate,
                ErrorKind::Blocked,
            ));
        }
        let seconds = value.get("p-time").and_then(Value::as_i64).unwrap_or(60);
        return Ok(SignedIn::Wait {
            ticket: ticket.to_owned(),
            seconds: seconds.max(1),
        });
    }
    read_token(&value, login.environment, login_key(login)).map(SignedIn::Token)
}

fn read_token(
    value: &Value,
    environment: TradovateEnvironment,
    login: String,
) -> Result<Token, ProviderError> {
    if let Some(text) = value
        .get("errorText")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    {
        return Err(ProviderError::new(
            DataSource::Tradovate,
            ErrorKind::Refused(Some(text.to_owned())),
        ));
    }
    let text = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_owned);
    let access = text("accessToken")
        .ok_or_else(|| ProviderError::malformed(DataSource::Tradovate, "no accessToken"))?;
    let expires_ms = text("expirationTime")
        .as_deref()
        .and_then(parse_iso8601)
        .ok_or_else(|| ProviderError::malformed(DataSource::Tradovate, "no expirationTime"))?;
    Ok(Token {
        access,
        md: text("mdAccessToken").unwrap_or_default(),
        environment,
        expires_ms,
        login,
    })
}
