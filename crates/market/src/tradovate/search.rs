//! Search: the products this build knows, each as its continuous contract (`@ES — E-mini S&P 500`),
//! found without asking anyone, and the contract months Tradovate's `GET /contract/suggest?t=…&l=…`
//! answers for the account: `[{"id":…,"name":"ESZ6",…}]`.

use super::Tradovate;
use super::auth::base_url;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::Request;
use crate::venue::search::{Cut, Found, NAME_SEPARATOR, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::contract::Contract;
use degenview_market_core::market::tradovate;
use serde_json::Value;

/// The hits kept of a search.
const HITS: usize = 30;
/// The contract months asked of Tradovate.
const SUGGESTIONS: usize = 20;

/// A contract search names no market: a refusal is the token's.
const STATUSES: Statuses = &[
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

fn product_hit(product: &Contract) -> SearchResult {
    SearchResult::new(
        DataSource::Tradovate,
        format!("{}{NAME_SEPARATOR}{}", product.symbol, product.name),
        product.symbol,
    )
}

/// A contract month Tradovate suggested, with its product's name where this build knows it.
fn month_hit(name: &str) -> SearchResult {
    let name = name.to_uppercase();
    let label = match tradovate::find(&name) {
        Some(product) => format!("{name}{NAME_SEPARATOR}{}", product.name),
        None => name.clone(),
    };
    SearchResult::new(DataSource::Tradovate, label, name)
}

/// The contract months of an answer that this build can name.
fn parse_suggestions(body: &str) -> Result<Vec<SearchResult>, ProviderError> {
    let rows: Vec<Value> = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Tradovate, error))?;
    Ok(rows
        .iter()
        .filter_map(|row| row.get("name")?.as_str())
        .filter(|name| tradovate::root_of(name).is_some())
        .map(month_hit)
        .collect())
}

impl SymbolSearch for Tradovate {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Found::none());
        }
        let token = self.auth.token()?;
        let url = format!(
            "{}/contract/suggest?t={}&l={SUGGESTIONS}",
            base_url(token.environment),
            crate::url::encode_component(query)
        );
        let bearer = format!("Bearer {}", token.access);
        let body = self.http.fetch(
            DataSource::Tradovate,
            &Request::get(&url)
                .headers(&[("Authorization", bearer.as_str())])
                .statuses(STATUSES),
        )?;
        let mut hits: Vec<SearchResult> = tradovate::matching(query).map(product_hit).collect();
        hits.extend(parse_suggestions(&body)?);
        Ok(Found::ranked(hits, query.to_uppercase(), Cut::First(HITS)))
    }

    /// The products, while a login is saved: without one no chart of them would open, and the
    /// picker says how to set Tradovate up instead.
    fn known_tickers(&self, query: &str) -> Found {
        if !self.auth.has_login() {
            return Found::none();
        }
        let query = query.trim();
        let hits = tradovate::matching(query).map(product_hit).collect();
        Found::ranked(hits, query.to_uppercase(), Cut::First(HITS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suggested_month_is_named_for_its_product_and_odd_names_are_left_out() {
        let hits =
            parse_suggestions(r#"[{"id":1,"name":"ESZ6"},{"id":2,"name":"ESZ6-ESH7"}]"#).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].full_symbol, "ESZ6");
        assert_eq!(
            hits[0].symbol,
            format!("ESZ6{NAME_SEPARATOR}E-mini S&P 500")
        );
    }
}
