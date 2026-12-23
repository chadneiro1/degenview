use super::Tradovate;
use crate::error::ErrorKind;
use crate::kline_endpoint::KlineEndpoint;
use crate::ports::clock::Clock;
use crate::ports::fakes::Rig;
use crate::ports::http::Error;
use crate::venue::search::SymbolSearch;
use degenview_market_core::Timeframe;
use degenview_market_core::calendar::iso8601;
use degenview_market_core::market::tradovate::{TradovateCredentials, TradovateEnvironment};
use serde_json::Value;
use std::time::Duration;

const SIGN_IN: &str = "/auth/accesstokenrequest";
const RENEW: &str = "/auth/renewAccessToken";

fn login() -> TradovateCredentials {
    TradovateCredentials {
        username: "trader".to_owned(),
        password: "pa55word".to_owned(),
        cid: "1234".to_owned(),
        secret: "s3cr3t".to_owned(),
        environment: TradovateEnvironment::Demo,
        device_id: "device-1".to_owned(),
    }
}

fn signed_in(rig: &Rig) -> Tradovate {
    rig.credentials.save_tradovate(login());
    Tradovate::new(&rig.context())
}

/// A token that runs out `minutes` after the rig's clock.
fn token_body(rig: &Rig, access: &str, minutes: i64) -> String {
    let expires = iso8601(rig.clock.now_ms() + minutes * 60_000);
    format!(
        r#"{{"accessToken":"{access}","mdAccessToken":"md-{access}","expirationTime":"{expires}","userId":1}}"#
    )
}

/// What the market data socket says to a history request for `bars`.
fn history(bars: &str) -> Vec<String> {
    vec![
        "o".to_owned(),
        r#"a[{"s":200,"i":0}]"#.to_owned(),
        "h".to_owned(),
        r#"a[{"s":200,"i":1,"d":{"mode":"RealTime","historicalId":7,"realtimeId":7}}]"#.to_owned(),
        format!(
            r#"a[{{"e":"chart","d":{{"charts":[{{"id":7,"td":20261218,"bars":[{bars}]}}]}}}}]"#
        ),
        r#"a[{"e":"chart","d":{"charts":[{"id":7,"eoh":true}]}}]"#.to_owned(),
    ]
}

fn bar(at: &str, close: f64) -> String {
    format!(
        r#"{{"timestamp":"{at}","open":{close},"high":{close},"low":{close},"close":{close},"upVolume":2,"downVolume":3,"upTicks":1,"downTicks":1,"bidVolume":2,"offerVolume":3}}"#
    )
}

fn script(rig: &Rig, messages: &[String]) {
    let messages: Vec<&str> = messages.iter().map(String::as_str).collect();
    rig.socket.script(&messages);
}

#[test]
fn a_history_signs_in_once_and_asks_for_minute_bars_on_the_socket() {
    let rig = Rig::default();
    rig.http.on(SIGN_IN, &token_body(&rig, "a1", 80));
    let tradovate = signed_in(&rig);
    script(
        &rig,
        &history(
            &[
                bar("2026-11-16T11:58:00.000Z", 6000.0),
                bar("2026-11-16T11:59:00.000Z", 6001.5),
            ]
            .join(","),
        ),
    );
    let candles = tradovate.page("@ES", Timeframe::MINUTE_1, 2, None).unwrap();
    assert_eq!(candles.len(), 2);
    assert_eq!(candles[1].close, 6001.5);
    assert_eq!(candles[1].volume, 5.0);
    assert_eq!(candles[1].close_time - candles[1].open_time, 59_999);

    let sent = rig.http.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].url.starts_with("https://demo.tradovateapi.com/v1"));
    let body: Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(body["name"], "trader");
    assert_eq!(body["cid"], 1234);
    assert_eq!(body["deviceId"], "device-1");

    let conversed = rig.socket.conversed();
    assert_eq!(conversed[0][0], "authorize\n0\n\nmd-a1");
    let (head, ask) = conversed[0][1].split_once("\n\n").unwrap();
    assert_eq!(head, "md/getChart\n1");
    let ask: Value = serde_json::from_str(ask).unwrap();
    assert_eq!(ask["symbol"], "@ES");
    assert_eq!(ask["chartDescription"]["underlyingType"], "MinuteBar");
    assert_eq!(ask["chartDescription"]["elementSize"], 1);
    assert_eq!(ask["timeRange"]["asMuchAsElements"], 2);
}

#[test]
fn an_older_page_ends_before_the_bar_it_was_asked_before() {
    let rig = Rig::default();
    rig.http.on(SIGN_IN, &token_body(&rig, "a1", 80));
    let tradovate = signed_in(&rig);
    let before = degenview_market_core::calendar::parse_iso8601("2026-11-16T10:00:00Z").unwrap();
    script(
        &rig,
        &history(
            &[
                bar("2026-11-16T09:00:00.000Z", 1.0),
                bar("2026-11-16T10:00:00.000Z", 2.0),
            ]
            .join(","),
        ),
    );
    let candles = tradovate
        .page("ESZ6", Timeframe::HOUR_1, 5, Some(before))
        .unwrap();
    assert_eq!(candles.iter().map(|c| c.close).collect::<Vec<_>>(), [1.0]);
    let ask: Value =
        serde_json::from_str(rig.socket.conversed()[0][1].split_once("\n\n").unwrap().1).unwrap();
    assert_eq!(
        ask["timeRange"]["closestTimestamp"],
        "2026-11-16T09:59:59.000Z"
    );
    assert_eq!(ask["chartDescription"]["elementSize"], 60);
}

#[test]
fn the_token_is_kept_then_renewed_before_it_runs_out() {
    let rig = Rig::default();
    rig.http.on(SIGN_IN, &token_body(&rig, "a1", 80));
    let tradovate = signed_in(&rig);
    script(&rig, &history(&bar("2026-11-16T11:59:00.000Z", 1.0)));
    script(&rig, &history(&bar("2026-11-16T11:59:00.000Z", 1.0)));
    tradovate.page("@ES", Timeframe::MINUTE_1, 1, None).unwrap();
    tradovate.page("@ES", Timeframe::MINUTE_1, 1, None).unwrap();
    assert_eq!(rig.http.sent().len(), 1, "one sign-in for both");

    // Ten minutes before it runs out, it is renewed with itself.
    rig.clock.advance(Duration::from_secs(70 * 60));
    rig.http.on(RENEW, &token_body(&rig, "a2", 80));
    script(&rig, &history(&bar("2026-11-16T13:09:00.000Z", 1.0)));
    tradovate.page("@ES", Timeframe::MINUTE_1, 1, None).unwrap();
    let sent = rig.http.sent();
    assert!(sent[1].url.ends_with(RENEW));
    assert_eq!(sent[1].headers[0].1, "Bearer a1");
    assert_eq!(rig.socket.conversed()[2][0], "authorize\n0\n\nmd-a2");
}

#[test]
fn a_sign_in_slowed_down_waits_and_sends_the_ticket_back() {
    let rig = Rig::default();
    rig.http.on(
        SIGN_IN,
        r#"{"p-ticket":"T1","p-time":30,"p-captcha":false}"#,
    );
    let tradovate = signed_in(&rig);
    let error = tradovate
        .page("@ES", Timeframe::MINUTE_1, 1, None)
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::RateLimited);
    // Asked again too soon: nothing is sent.
    let again = tradovate
        .page("@ES", Timeframe::MINUTE_1, 1, None)
        .unwrap_err();
    assert_eq!(again.kind, ErrorKind::RateLimited);
    assert_eq!(rig.http.sent().len(), 1);

    rig.clock.advance(Duration::from_secs(31));
    rig.http.on(SIGN_IN, &token_body(&rig, "a1", 80));
    script(&rig, &history(&bar("2026-11-16T12:00:00.000Z", 1.0)));
    tradovate.page("@ES", Timeframe::MINUTE_1, 1, None).unwrap();
    let body: Value = serde_json::from_str(rig.http.sent()[1].body.as_deref().unwrap()).unwrap();
    assert_eq!(body["p-ticket"], "T1");
}

#[test]
fn a_captcha_a_second_factor_or_a_wrong_password_is_said_and_no_login_is_missing_key() {
    let rig = Rig::default();
    let tradovate = Tradovate::new(&rig.context());
    assert_eq!(
        tradovate
            .page("@ES", Timeframe::MINUTE_1, 1, None)
            .unwrap_err()
            .kind,
        ErrorKind::MissingKey
    );
    rig.credentials.save_tradovate(login());
    rig.http
        .on(SIGN_IN, r#"{"p-ticket":"T","p-time":5,"p-captcha":true}"#)
        // What an account whose two-factor check is a passkey answers, once its device is
        // approved.
        .on(
            SIGN_IN,
            r#"{"mfa":{"h":"H","trustedSignInEnabled":false,"totpEnabled":false,"webAuthnEnabled":true,"smsEnabled":false}}"#,
        )
        .on(
            SIGN_IN,
            r#"{"errorText":"Incorrect username or password. Please try again."}"#,
        );
    assert_eq!(
        tradovate
            .page("@ES", Timeframe::MINUTE_1, 1, None)
            .unwrap_err()
            .kind,
        ErrorKind::Blocked
    );
    assert_eq!(
        tradovate
            .page("@ES", Timeframe::MINUTE_1, 1, None)
            .unwrap_err()
            .kind,
        ErrorKind::SecondFactor
    );
    assert_eq!(
        tradovate
            .page("@ES", Timeframe::MINUTE_1, 1, None)
            .unwrap_err()
            .kind,
        ErrorKind::Refused(Some(
            "Incorrect username or password. Please try again.".to_owned()
        ))
    );
}

#[test]
fn a_market_the_account_has_no_data_for_is_not_in_its_plan() {
    let rig = Rig::default();
    rig.http.on(SIGN_IN, &token_body(&rig, "a1", 80));
    let tradovate = signed_in(&rig);
    rig.socket.script(&[
        "o",
        r#"a[{"s":200,"i":0}]"#,
        r#"a[{"s":404,"i":1,"d":"Symbol is inaccessible"}]"#,
    ]);
    let error = tradovate
        .page("@ES", Timeframe::MINUTE_1, 1, None)
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotInPlan);
}

#[test]
fn a_refused_socket_sign_in_signs_in_again_once() {
    let rig = Rig::default();
    rig.http
        .on(SIGN_IN, &token_body(&rig, "a1", 80))
        .on(SIGN_IN, &token_body(&rig, "a2", 80));
    let tradovate = signed_in(&rig);
    rig.socket
        .script(&["o", r#"a[{"s":401,"i":0,"d":"Access is denied"}]"#]);
    script(&rig, &history(&bar("2026-11-16T12:00:00.000Z", 1.0)));
    tradovate.page("@ES", Timeframe::MINUTE_1, 1, None).unwrap();
    let conversed = rig.socket.conversed();
    assert_eq!(conversed[0][0], "authorize\n0\n\nmd-a1");
    assert_eq!(conversed[1][0], "authorize\n0\n\nmd-a2");
}

#[test]
fn a_dropped_socket_is_a_network_failure() {
    let rig = Rig::default();
    rig.http.on(SIGN_IN, &token_body(&rig, "a1", 80));
    let tradovate = signed_in(&rig);
    rig.socket
        .fail_conversation(Error::Network("reset".to_owned()));
    let error = tradovate
        .page("@ES", Timeframe::MINUTE_1, 1, None)
        .unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Transport(_)), "{error:?}");
}

#[test]
fn search_finds_the_products_and_the_months_tradovate_suggests() {
    let rig = Rig::default();
    rig.http.on(SIGN_IN, &token_body(&rig, "a1", 80)).on(
        "/contract/suggest",
        r#"[{"id":1,"name":"MNQZ6"},{"id":2,"name":"MNQH7"}]"#,
    );
    let tradovate = signed_in(&rig);
    let found = tradovate.search_tickers("mnq").unwrap();
    let ids: Vec<&str> = found
        .hits
        .iter()
        .map(|hit| hit.full_symbol.as_str())
        .collect();
    assert_eq!(ids, ["@MNQ", "MNQZ6", "MNQH7"]);
    let suggest = &rig.http.sent()[1];
    assert!(
        suggest.url.contains("/contract/suggest?t=mnq&l=20"),
        "{}",
        suggest.url
    );
    assert_eq!(suggest.headers[0].1, "Bearer a1");

    // While Tradovate cannot be reached the products are still listed beside the failure.
    rig.http
        .fail("/contract/suggest", Error::Network("offline".to_owned()));
    assert!(tradovate.search_tickers("es").is_err());
    let known = tradovate.known_tickers("es");
    assert!(known.hits.iter().any(|hit| hit.full_symbol == "@ES"));

    // Without a login nothing is listed: no chart of it would open.
    let rig = Rig::default();
    let tradovate = Tradovate::new(&rig.context());
    let error = tradovate.search_tickers("es").unwrap_err();
    assert_eq!(error.kind, ErrorKind::MissingKey);
    assert!(tradovate.known_tickers("es").hits.is_empty());
}

#[test]
fn a_tested_login_is_the_session_its_charts_use_once_it_is_saved() {
    let rig = Rig::default();
    rig.http.on(SIGN_IN, &token_body(&rig, "a1", 80));
    let tradovate = Tradovate::new(&rig.context());
    script(&rig, &history(&bar("2026-11-16T11:59:00.000Z", 6001.5)));
    tradovate.test_connection(&login()).unwrap();

    rig.credentials.save_tradovate(login());
    script(&rig, &history(&bar("2026-11-16T11:59:00.000Z", 6001.5)));
    tradovate.page("@ES", Timeframe::MINUTE_1, 1, None).unwrap();
    assert_eq!(
        rig.http.sent().len(),
        1,
        "one sign-in for the test and the chart"
    );
}

#[test]
fn a_test_without_cme_data_says_the_plan_lacks_it() {
    let rig = Rig::default();
    rig.http.on(SIGN_IN, &token_body(&rig, "a1", 80));
    let tradovate = Tradovate::new(&rig.context());
    rig.socket.script(&[
        "o",
        r#"a[{"s":200,"i":0}]"#,
        r#"a[{"s":400,"i":1,"d":"Symbol is inaccessible"}]"#,
    ]);
    let error = tradovate.test_connection(&login()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotInPlan);
}
