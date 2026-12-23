//! Candles: `md/getChart` with `"underlyingType":"MinuteBar"` and `elementSize` minutes, the
//! `asMuchAsElements` newest bars up to `closestTimestamp` (the newest of all without one), oldest
//! first. A bar is `{"timestamp":"2026-12-18T14:30:00.000Z","open":…,"high":…,"low":…,"close":…,
//! "upVolume":…,"downVolume":…,…}`, stamped at its open; its volume is what traded on upticks and
//! downticks together.
//!
//! Tradovate keeps minute bars of most products back to 2017. One answer holds at most about two
//! months of them, so an older history is paged back from the oldest bar held.

use super::Tradovate;
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::ticker::number;
use degenview_market_core::calendar::{iso8601, parse_iso8601};
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::{Value, json};
use std::time::Duration;

const PAGING: Paging = Paging {
    page: 5_000,
    // Ten answers: five weeks of minutes, or years of hours.
    max_candles: 50_000,
    pause: Duration::ZERO,
    // An answer holds as many bars as asked unless the history begins inside it.
    history_start: HistoryStart::ShortPage,
};

/// The `md/getChart` body for `limit` bars of `base` that open before `before`.
pub(super) fn chart_body(id: &str, base: Timeframe, limit: usize, before: Option<i64>) -> Value {
    let mut time_range = json!({"asMuchAsElements": limit});
    if let Some(before_ms) = before {
        // `closestTimestamp` takes the bar that opens at it, `before` does not.
        time_range["closestTimestamp"] = Value::from(iso8601(before_ms - 1));
    }
    json!({
        "symbol": id,
        "chartDescription": {
            "underlyingType": "MinuteBar",
            "elementSize": base.nominal_ms() / 60_000,
            "elementSizeUnit": "UnderlyingUnits",
            "withHistogram": false,
        },
        "timeRange": time_range,
    })
}

/// A bar of a chart entry, `step_ms` long.
pub(super) fn parse_bar(bar: &Value, step_ms: i64) -> Option<Kline> {
    let open_time = parse_iso8601(bar.get("timestamp")?.as_str()?)?;
    let price = |name: &str| number(bar.get(name));
    let volume = |name: &str| number(bar.get(name)).unwrap_or(0.0);
    Some(Kline {
        open_time,
        close_time: open_time.checked_add(step_ms - 1)?,
        open: price("open")?,
        high: price("high")?,
        low: price("low")?,
        close: price("close")?,
        volume: volume("upVolume") + volume("downVolume"),
    })
}

/// The bars of chart entries, oldest first, each once.
pub(super) fn parse_bars(entries: &[Value], step_ms: i64) -> Result<Vec<Kline>, ProviderError> {
    let mut candles = Vec::new();
    for bar in entries
        .iter()
        .filter_map(|entry| entry.get("bars")?.as_array())
        .flatten()
    {
        candles
            .push(parse_bar(bar, step_ms).ok_or_else(|| {
                ProviderError::malformed(DataSource::Tradovate, "unreadable bar")
            })?);
    }
    candles.sort_by_key(|candle| candle.open_time);
    // A bar sent again as it formed: the last word on it stands.
    candles.reverse();
    candles.dedup_by_key(|candle| candle.open_time);
    candles.reverse();
    Ok(candles)
}

impl KlineEndpoint for Tradovate {
    const SOURCE: DataSource = DataSource::Tradovate;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let entries = self.chart(&chart_body(id, base, limit, before))?;
        let mut candles = parse_bars(&entries, base.nominal_ms())?;
        if let Some(before_ms) = before {
            candles.retain(|candle| candle.open_time < before_ms);
        }
        candles.drain(..candles.len().saturating_sub(limit));
        Ok(candles)
    }
}

impl CandleSource for Tradovate {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}
