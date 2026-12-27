//! Watchlist prices. Tradovate's quotes name a contract by its number, not its name, so a market is
//! priced by its newest hours instead, as a chart would ask: the last close, and the last close of
//! the trading day before as the price then. Two days and a little are asked, so a Monday morning
//! still reaches Friday's close.

use super::Tradovate;
use super::klines::{chart_body, parse_bars};
use crate::error::{ErrorKind, ProviderError};
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Kline, Timeframe};

/// The hours asked: Friday's afternoon from Monday morning.
const HOURS: usize = 72;

/// What `candles`, hours of `symbol` oldest first, say at `now_ms`.
fn hour_quote(symbol: &str, candles: &[Kline], now_ms: i64) -> Option<SourceQuote> {
    let last = candles.last()?;
    let grid = DataSource::Tradovate.market_grid(symbol);
    let today_open_ms = grid.bucket_start_ms(Timeframe::DAY_1, now_ms);
    Some(SourceQuote {
        price: last.close,
        previous_day_price: candles
            .iter()
            .rfind(|candle| candle.open_time < today_open_ms)
            .map(|candle| candle.close),
        timestamp_ms: Some(last.close_time.min(now_ms)),
        market_closed: !grid.trades_at(now_ms),
        ..SourceQuote::default()
    })
}

impl QuoteSource for Tradovate {
    fn batch_size(&self, _market: Market) -> usize {
        20
    }

    fn fetch_quotes(
        &self,
        _market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let mut outcome = Outcome::default();
        let hour = Timeframe::HOUR_1;
        for (index, request) in requests.iter().enumerate() {
            let symbol = request.symbol.as_str();
            let answer = self
                .chart(&chart_body(symbol, hour, HOURS, None))
                .and_then(|entries| parse_bars(&entries, hour.nominal_ms()));
            match answer {
                Ok(candles) => {
                    if let Some(quote) = hour_quote(symbol, &candles, self.clock.now_ms()) {
                        outcome.quotes.insert(symbol.to_owned(), quote);
                    }
                }
                Err(error) if error.kind == ErrorKind::UnknownSymbol => {
                    outcome.rejected.insert(symbol.to_owned());
                }
                Err(error) => {
                    // The login or the account's data was refused: the rest would be too.
                    let left = requests[index..]
                        .iter()
                        .map(|request| request.symbol.as_str().to_owned())
                        .collect();
                    outcome.failed.push((left, error));
                    break;
                }
            }
        }
        Ok(outcome.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::calendar::parse_iso8601;

    fn hour(at: &str, close: f64) -> Kline {
        let open_time = parse_iso8601(at).unwrap();
        Kline {
            open_time,
            close_time: open_time + 3_599_999,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        }
    }

    #[test]
    fn the_day_before_is_the_last_close_before_the_session_opened() {
        // Thursday 17 December 2026: the session opened at 18:00 New York (23:00 UTC) the evening
        // before.
        let candles = [
            hour("2026-12-16T21:00:00Z", 100.0),
            hour("2026-12-16T23:00:00Z", 101.0),
            hour("2026-12-17T15:00:00Z", 105.0),
        ];
        let now = parse_iso8601("2026-12-17T15:30:00Z").unwrap();
        let quote = hour_quote("@ES", &candles, now).unwrap();
        assert_eq!(quote.price, 105.0);
        assert_eq!(quote.previous_day_price, Some(100.0));
        assert!(!quote.market_closed);
    }

    #[test]
    fn a_saturday_is_shut() {
        let candles = [hour("2026-12-18T21:00:00Z", 100.0)];
        let saturday = parse_iso8601("2026-12-19T15:00:00Z").unwrap();
        assert!(hour_quote("@ES", &candles, saturday).unwrap().market_closed);
    }
}
