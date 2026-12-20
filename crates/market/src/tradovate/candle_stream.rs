//! A chart's forming candle: on one connection, signed in afresh at each connect, an `md/getChart`
//! for each market asking for its newest two bars, after which Tradovate sends each bar again as it
//! forms (an entry whose `s` is empty) and the next one when it opens.
//!
//! The bars name their chart by the subscription Tradovate gave it, which only the answer to its
//! request says (`{"s":200,"i":n,"d":{"realtimeId":…}}`): the parser keeps which request asked
//! for which market, and learns each subscription from its answer.

use super::Tradovate;
use super::klines::{chart_body, parse_bar};
use super::wire::{self, KEEPALIVE, authorize, chart_entries, messages, request};
use crate::venue::socket::Session;
use crate::venue::socket::{Frame, SignIn};
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A quiet product (a grain at night, any of them at the weekend) sends nothing for long spells;
/// the connection is Tradovate's heartbeat's to vouch for.
const MAX_DATA_SILENCE: Duration = Duration::from_secs(900);

/// The charts one connection follows; more take more connections, which Tradovate allows fifty
/// of. A workspace has a handful.
const MAX_CHARTS: usize = 50;

/// The number of the request for `symbols[index]`: the sign-in is 0.
fn request_id(index: usize) -> i64 {
    index as i64 + 1
}

/// Reads the bars of a connection's frames as `(market, kline)` updates.
struct Reader {
    symbols: Vec<String>,
    step_ms: i64,
    /// Each subscription's market, learnt from the answers to the requests.
    subscriptions: Mutex<HashMap<i64, String>>,
}

impl Reader {
    fn read(&self, text: &str) -> Vec<(String, Kline)> {
        let mut subscriptions = lock(&self.subscriptions);
        for message in messages(text) {
            let Some(id) = message.get("i").and_then(Value::as_i64) else {
                continue;
            };
            let Some(symbol) = usize::try_from(id - 1)
                .ok()
                .and_then(|i| self.symbols.get(i))
            else {
                continue;
            };
            let answer = message.get("d");
            for key in ["realtimeId", "historicalId", "subscriptionId"] {
                if let Some(subscription) = answer.and_then(|d| d.get(key)).and_then(Value::as_i64)
                {
                    subscriptions.insert(subscription, symbol.clone());
                }
            }
        }
        chart_entries(text)
            .iter()
            .filter_map(|entry| {
                let symbol = subscriptions.get(&entry.get("id")?.as_i64()?)?.clone();
                let bars = entry.get("bars")?.as_array()?;
                Some(
                    bars.iter()
                        .filter_map(|bar| parse_bar(bar, self.step_ms))
                        .map(move |kline| (symbol.clone(), kline))
                        .collect::<Vec<_>>(),
                )
            })
            .flatten()
            .collect()
    }
}

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::Tradovate)];

impl CandleStream for Tradovate {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(
        &self,
        _listing: Listing,
        symbols: &[VenueSymbol],
        base: Timeframe,
    ) -> Option<CandleSockets> {
        if !DataSource::Tradovate.natives().contains(&base) {
            return None;
        }
        let chunks: Vec<Vec<VenueSymbol>> = symbols.chunks(MAX_CHARTS).map(<[_]>::to_vec).collect();
        let sessions = chunks
            .iter()
            .enumerate()
            .map(|(number, chunk)| self.session(chunk, number * MAX_CHARTS, base))
            .collect();
        // One reader for every connection: a request's number is that of its market among them
        // all, so an answer read from any connection names the right one.
        let reader = Reader {
            symbols: symbols.iter().map(|s| s.as_str().to_owned()).collect(),
            step_ms: base.nominal_ms(),
            subscriptions: Mutex::default(),
        };
        Some(CandleSockets {
            sessions,
            markets: Some(chunks),
            parse: Arc::new(move |frame: Frame<'_>| {
                frame
                    .text()
                    .map(|text| reader.read(text))
                    .unwrap_or_default()
            }),
        })
    }
}

impl Tradovate {
    /// One connection following `symbols`, the markets from `first` on among those asked for,
    /// signed in afresh at each connect.
    fn session(&self, symbols: &[VenueSymbol], first: usize, base: Timeframe) -> Session {
        let auth = Arc::clone(&self.auth);
        let sign_in: SignIn = Arc::new(move || auth.token().ok().map(|token| authorize(&token.md)));
        Session {
            url: wire::URL.to_owned(),
            host: wire::HOST.to_owned(),
            port: wire::PORT,
            sign_in: Some(sign_in),
            subscribe: symbols
                .iter()
                .enumerate()
                .map(|(index, symbol)| {
                    request(
                        "md/getChart",
                        request_id(first + index),
                        &chart_body(symbol.as_str(), base, 2, None),
                    )
                })
                .collect(),
            max_data_silence: MAX_DATA_SILENCE,
            keepalive: KEEPALIVE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_are_told_apart_by_the_subscription_their_request_was_given() {
        let reader = Reader {
            symbols: vec!["@ES".to_owned(), "@NQ".to_owned()],
            step_ms: 60_000,
            subscriptions: Mutex::default(),
        };
        assert!(
            reader
                .read(r#"a[{"s":200,"i":1,"d":{"historicalId":7,"realtimeId":7}}]"#)
                .is_empty()
        );
        reader.read(r#"a[{"s":200,"i":2,"d":{"historicalId":9,"realtimeId":9}}]"#);
        let bar = |id: i64, close: f64| {
            format!(
                r#"a[{{"e":"chart","d":{{"charts":[{{"id":{id},"s":"","bars":[{{"timestamp":"2026-12-18T15:00:00.000Z","open":1,"high":2,"low":0.5,"close":{close},"upVolume":3,"downVolume":4}}]}}]}}}}]"#
            )
        };
        let es = reader.read(&bar(7, 6000.25));
        assert_eq!(es.len(), 1);
        assert_eq!(es[0].0, "@ES");
        assert_eq!(es[0].1.close, 6000.25);
        assert_eq!(es[0].1.volume, 7.0);
        assert_eq!(reader.read(&bar(9, 21000.0))[0].0, "@NQ");
        assert!(
            reader.read(&bar(5, 1.0)).is_empty(),
            "a chart nobody asked for"
        );
    }
}
