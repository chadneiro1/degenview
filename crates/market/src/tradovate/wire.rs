//! The market data socket (`wss://md.tradovateapi.com/v1/websocket`, the same for live and demo
//! accounts) and what every request on it shares.
//!
//! Its frames are SockJS's: `o` when the connection opens, `h` as a heartbeat every couple of
//! seconds, `a[…]` carrying a JSON array of messages and `c[code,"reason"]` before it closes. The
//! client sends `[]` when it has said nothing for 2.5 seconds; a connection silent for 15 seconds
//! is dropped. A request is four lines, `endpoint`, a number of the client's choosing, a query and
//! a JSON body, every line written even when empty; its answer is `{"s":200,"i":n,"d":…}` in an
//! `a` frame. The first request is `authorize` with the `mdAccessToken`.
//!
//! A history is `md/getChart`: its answer names the subscription, then `{"e":"chart","d":
//! {"charts":[{"id":…,"bars":[…]}]}}` brings the bars, a few hundred at a time, and an entry
//! `{"id":…,"eoh":true}` says the history is over (live bars follow, which a history does not
//! wait for: the connection is closed).

use super::Tradovate;
use super::auth::Token;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::socket::{Conversation, Heard, Step};
use crate::venue::socket::Keepalive;
use degenview_market_core::market::tradovate::TradovateCredentials;
use degenview_market_core::{DataSource, Timeframe};
use serde_json::Value;
use std::time::Duration;

pub(super) const URL: &str = "wss://md.tradovateapi.com/v1/websocket";
pub(super) const HOST: &str = "md.tradovateapi.com";
pub(super) const PORT: u16 = 443;

/// What a client that is only listening sends, and how often.
pub(super) const BEAT: (&str, Duration) = ("[]", Duration::from_millis(2_500));

/// A live feed beats as a conversation does; Tradovate's own heartbeat, `h`, is the answer, and
/// a quiet socket is probed with a ping frame.
pub(super) const KEEPALIVE: Keepalive = Keepalive::Beat {
    ping: BEAT.0,
    pong: "h",
    every: BEAT.1,
};

/// The number the sign-in is sent under; requests after it count from 1.
const SIGN_IN_ID: i64 = 0;

/// A request: its endpoint, its number and its JSON body.
pub(super) fn request(endpoint: &str, id: i64, body: &Value) -> String {
    format!("{endpoint}\n{id}\n\n{body}")
}

/// The sign-in of a connection.
pub(super) fn authorize(md_token: &str) -> String {
    format!("authorize\n{SIGN_IN_ID}\n\n{md_token}")
}

/// The messages an `a` frame carries; none for any other frame.
pub(super) fn messages(text: &str) -> Vec<Value> {
    text.strip_prefix('a')
        .and_then(|array| serde_json::from_str::<Vec<Value>>(array).ok())
        .unwrap_or_default()
}

/// The answer to request `id` in `text`, if it carries one.
pub(super) fn answer_to(text: &str, id: i64) -> Option<Value> {
    messages(text)
        .into_iter()
        .find(|message| message.get("i").and_then(Value::as_i64) == Some(id))
}

/// Whether an answer says yes.
fn is_ok(answer: &Value) -> bool {
    answer.get("s").and_then(Value::as_i64) == Some(200)
}

/// The `charts` entries of the `chart` events in `text`.
pub(super) fn chart_entries(text: &str) -> Vec<Value> {
    messages(text)
        .into_iter()
        .filter(|message| message.get("e").and_then(Value::as_str) == Some("chart"))
        .filter_map(|mut message| {
            message
                .get_mut("d")?
                .get_mut("charts")?
                .as_array_mut()
                .map(std::mem::take)
        })
        .flatten()
        .collect()
}

/// What a refusal of a request means. Tradovate words them: `"Symbol is inaccessible"` is a
/// market the account's market data does not include (its API access has no CME licence, or no
/// subscription to that exchange); an unknown contract says it is not found.
fn refusal(answer: &Value) -> ProviderError {
    let text = match answer.get("d") {
        Some(Value::String(text)) => Some(text.clone()),
        Some(other) => other
            .get("errorText")
            .and_then(Value::as_str)
            .map(str::to_owned),
        None => None,
    };
    let lower = text.as_deref().unwrap_or_default().to_ascii_lowercase();
    let kind = match answer.get("s").and_then(Value::as_i64) {
        Some(401) => ErrorKind::Unauthorized,
        Some(429) => ErrorKind::RateLimited,
        _ if lower.contains("inaccessible") => ErrorKind::NotInPlan,
        _ if lower.contains("not found") || lower.contains("unknown") => ErrorKind::UnknownSymbol,
        _ => ErrorKind::Refused(text),
    };
    ProviderError::new(DataSource::Tradovate, kind)
}

impl Tradovate {
    /// The chart entries of the history `body` asks `md/getChart` for, up to the end of the
    /// history: a greeting, the sign-in, the request, and its bars.
    pub(super) fn chart(&self, body: &Value) -> Result<Vec<Value>, ProviderError> {
        let token = self.auth.token()?;
        match self.chart_with(&token, body) {
            Err(error) if error.kind == ErrorKind::Unauthorized => {
                // A token the server stopped taking (another sign-in closed its session): one more
                // try with a new one.
                self.auth.forget();
                self.chart_with(&self.auth.token()?, body)
            }
            other => other,
        }
    }

    /// Settings ▸ Tradovate ▸ Test Connection: a sign-in with the login typed on the page, saved or
    /// not, then the newest minutes of the E-mini S&P 500, which only an account whose API access
    /// has CME's market data is given.
    pub fn test_connection(&self, login: &TradovateCredentials) -> Result<(), ProviderError> {
        let token = self.auth.token_for(login)?;
        let body = super::klines::chart_body("@ES", Timeframe::MINUTE_1, 2, None);
        self.chart_with(&token, &body).map(|_| ())
    }

    fn chart_with(&self, token: &Token, body: &Value) -> Result<Vec<Value>, ProviderError> {
        const ASK_ID: i64 = 1;
        let greeted = |text: &str| {
            if text.starts_with('o') {
                Heard::Next
            } else {
                Heard::Waiting
            }
        };
        let signed_in = |text: &str| match answer_to(text, SIGN_IN_ID) {
            Some(answer) if is_ok(&answer) => Heard::Next,
            Some(_) => Heard::Stop,
            None => Heard::Waiting,
        };
        let history_over = |text: &str| {
            if answer_to(text, ASK_ID).is_some_and(|answer| !is_ok(&answer)) {
                return Heard::Stop;
            }
            let over = chart_entries(text)
                .iter()
                .any(|entry| entry.get("eoh").and_then(Value::as_bool) == Some(true));
            if over { Heard::Next } else { Heard::Waiting }
        };
        let sign_in = authorize(&token.md);
        let ask = request("md/getChart", ASK_ID, body);
        let heard = self
            .socket
            .converse(&Conversation {
                url: URL,
                host: HOST,
                port: PORT,
                steps: &[
                    Step {
                        send: None,
                        until: &greeted,
                    },
                    Step {
                        send: Some(&sign_in),
                        until: &signed_in,
                    },
                    Step {
                        send: Some(&ask),
                        until: &history_over,
                    },
                ],
                beat: Some(BEAT),
                pace: None,
            })
            .map_err(|error| ProviderError::http(DataSource::Tradovate, error))?;
        for (id, refused_as) in [(SIGN_IN_ID, Some(ErrorKind::Unauthorized)), (ASK_ID, None)] {
            if let Some(answer) = heard
                .iter()
                .find_map(|text| answer_to(text, id))
                .filter(|answer| !is_ok(answer))
            {
                return Err(refused_as
                    .map(|kind| ProviderError::new(DataSource::Tradovate, kind))
                    .unwrap_or_else(|| refusal(&answer)));
            }
        }
        Ok(heard.iter().flat_map(|text| chart_entries(text)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_request_writes_every_line_even_the_empty_query() {
        assert_eq!(
            request("md/getChart", 3, &json!({"symbol": "ESZ6"})),
            "md/getChart\n3\n\n{\"symbol\":\"ESZ6\"}"
        );
        assert_eq!(authorize("tok"), "authorize\n0\n\ntok");
    }

    #[test]
    fn only_an_a_frame_carries_messages() {
        assert_eq!(messages("o"), Vec::<Value>::new());
        assert_eq!(messages("h"), Vec::<Value>::new());
        assert_eq!(messages(r#"a[{"s":200,"i":0}]"#), [json!({"s":200,"i":0})]);
        assert!(answer_to(r#"a[{"s":200,"i":0}]"#, 0).is_some());
        assert!(answer_to(r#"a[{"s":200,"i":0}]"#, 1).is_none());
    }

    #[test]
    fn a_refusal_says_what_kind_it_is() {
        let kind = |answer: Value| refusal(&answer).kind;
        assert_eq!(
            kind(json!({"s":404,"i":1,"d":"Symbol is inaccessible"})),
            ErrorKind::NotInPlan
        );
        assert_eq!(kind(json!({"s":401,"i":1})), ErrorKind::Unauthorized);
        assert_eq!(
            kind(json!({"s":400,"i":1,"d":"Contract not found"})),
            ErrorKind::UnknownSymbol
        );
        assert_eq!(
            kind(json!({"s":500,"i":1,"d":"Busy"})),
            ErrorKind::Refused(Some("Busy".to_owned()))
        );
    }
}
