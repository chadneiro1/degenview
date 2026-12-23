//! Tradovate: CME Group futures (`@ES`, `ESZ6`) from the market data of the user's own Tradovate
//! account. It needs a login (Settings ▸ Tradovate: the account's username and password and the
//! API key its holder generated) and, for the data itself, the account's API access with CME's
//! licence for market data, which Tradovate checks itself: without it every chart is refused.
//!
//! Its concerns are beside this file: `auth` (the access token, renewed before it runs out),
//! `wire` (the market data socket's framing and the conversation every history request is),
//! `klines` (candles), `search` (the products and the account's contract months), `quotes`
//! (watchlist prices) and `candle_stream` (a chart's forming candle).
//!
//! Tradovate's terms ask that its data be kept no longer than a day: candles are held only in
//! memory, as every venue's are, and never archived.

mod auth;
mod candle_stream;
mod klines;
mod quotes;
mod search;
#[cfg(test)]
mod tests;
mod wire;

use self::auth::Auth;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::ports::socket::Socket;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::CandleStream;
use degenview_market_core::DataSource;
use std::sync::Arc;
use std::time::Duration;

pub struct Tradovate {
    auth: Arc<Auth>,
    http: Arc<dyn Http>,
    socket: Arc<dyn Socket>,
    clock: Arc<dyn Clock>,
}

impl Tradovate {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            auth: Arc::new(Auth::new(
                context.http.clone(),
                context.clock.clone(),
                context.credentials.clone(),
            )),
            http: context.http.clone(),
            socket: context.socket.clone(),
            clock: context.clock.clone(),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Tradovate,
    // A history is a conversation on a socket of its own, a sign-in each time: a held series is
    // refreshed by its last few candles instead.
    caching: Caching::Always(Duration::ZERO),
    pace: None,
};

impl Venue for Tradovate {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }

    fn candle_stream(&self) -> Option<&dyn CandleStream> {
        Some(self)
    }
}
