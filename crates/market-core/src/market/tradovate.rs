//! The CME Group futures Tradovate charts. A fixed list of products, as [`contract`](super::contract)'s
//! is for Yahoo, so that every answer about one (its name, its price's places and currency, its
//! hours, that it is a future) comes from the symbol alone, with no request.
//!
//! Tradovate names a contract month by its product, the month's letter and the year's last digit
//! (`ESZ6`, `MNQH7`, `6EM6`), and the product's continuous contract with an `@` (`@ES`), which
//! Tradovate rolls itself. Both are filed under the product's entry here.
//!
//! Every one of them trades on the Globex week: from Sunday 18:00 New York to Friday 17:00, with an
//! hour's break each evening ([`Grid::Globex`]), but the grains, which keep CBOT's shorter day
//! ([`Grid::Grains`]). Tradovate's data is current: nothing is delayed.

use super::bucket::Grid;
use super::contract::{Contract, ContractKind};
use serde::{Deserialize, Serialize};

/// Which of Tradovate's two systems an account belongs to. Each signs in on its own host; the
/// market data host is the same for both.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TradovateEnvironment {
    /// Funded accounts.
    #[default]
    Live,
    /// Simulated accounts.
    Demo,
}

impl TradovateEnvironment {
    pub const ALL: [Self; 2] = [Self::Live, Self::Demo];

    /// The environment written as `live` or `demo`, in any case.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "live" => Some(Self::Live),
            "demo" => Some(Self::Demo),
            _ => None,
        }
    }
}

/// What signs DegenView in to a Tradovate account: the account's username and password, and the
/// API key (`cid` and its secret) the account holder generated in Tradovate's Application
/// Settings ▸ API Access. `device_id` names this computer to Tradovate for good, which its
/// two-factor checks go by.
#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct TradovateCredentials {
    pub username: String,
    pub password: String,
    pub cid: String,
    pub secret: String,
    #[serde(default)]
    pub environment: TradovateEnvironment,
    pub device_id: String,
}

/// Names the account and leaves the password and secret out.
impl std::fmt::Debug for TradovateCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TradovateCredentials")
            .field("username", &self.username)
            .field("cid", &self.cid)
            .field("environment", &self.environment)
            .finish_non_exhaustive()
    }
}

/// The letters of a contract's month, January to December.
const MONTH_CODES: &[u8; 12] = b"FGHJKMNQUVXZ";

const fn future(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    decimals: u8,
) -> Contract {
    Contract {
        symbol,
        name,
        aliases,
        kind: ContractKind::Future,
        currency: "USD",
        decimals,
        grid: Grid::Globex,
        has_daily_volume: true,
        delay: None,
        steps_per_point: None,
    }
}

/// A US Treasury future: priced in thirty-seconds of a point and parts of one, `steps_per_point`
/// in all, written to five places.
const fn treasury(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    steps_per_point: u32,
) -> Contract {
    Contract {
        steps_per_point: Some(steps_per_point),
        ..future(symbol, name, aliases, 5)
    }
}

/// A CBOT grain or oilseed, priced in `currency`: US cents (`USX`) for most, dollars for meal.
const fn grain(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    currency: &'static str,
    decimals: u8,
) -> Contract {
    Contract {
        currency,
        grid: Grid::Grains,
        ..future(symbol, name, aliases, decimals)
    }
}

/// The products, each by its continuous contract. Places follow each product's tick: `0.25` is
/// two, `0.1` one, `0.005` three.
pub const PRODUCTS: [Contract; 42] = [
    future("@ES", "E-mini S&P 500", &["ES"], 2),
    future("@MES", "Micro E-mini S&P 500", &["MES"], 2),
    future("@NQ", "E-mini Nasdaq 100", &["NQ"], 2),
    future("@MNQ", "Micro E-mini Nasdaq 100", &["MNQ"], 2),
    future("@YM", "E-mini Dow", &["YM"], 0),
    future("@MYM", "Micro E-mini Dow", &["MYM"], 0),
    future("@RTY", "E-mini Russell 2000", &["RTY"], 1),
    future("@M2K", "Micro E-mini Russell 2000", &["M2K"], 1),
    future("@NKD", "Nikkei 225 (Dollar)", &["NKD"], 0),
    future("@CL", "Crude Oil", &["CL", "WTI"], 2),
    future("@MCL", "Micro Crude Oil", &["MCL"], 2),
    future("@QM", "E-mini Crude Oil", &["QM"], 3),
    future("@NG", "Natural Gas", &["NG", "NATGAS"], 3),
    future("@QG", "E-mini Natural Gas", &["QG"], 3),
    future("@RB", "RBOB Gasoline", &["RB"], 4),
    future("@HO", "Heating Oil", &["HO"], 4),
    future("@GC", "Gold", &["GC", "GOLD"], 1),
    future("@MGC", "Micro Gold", &["MGC"], 1),
    future("@SI", "Silver", &["SI", "SILVER"], 3),
    future("@SIL", "Micro Silver", &["SIL"], 3),
    future("@HG", "Copper", &["HG", "COPPER"], 4),
    future("@PL", "Platinum", &["PL", "PLATINUM"], 1),
    future("@6E", "Euro FX", &["6E"], 5),
    future("@M6E", "Micro Euro FX", &["M6E"], 4),
    future("@6B", "British Pound", &["6B"], 4),
    future("@6J", "Japanese Yen", &["6J"], 7),
    future("@6A", "Australian Dollar", &["6A"], 5),
    future("@6C", "Canadian Dollar", &["6C"], 5),
    future("@6S", "Swiss Franc", &["6S"], 5),
    future("@BTC", "Bitcoin", &["BTC"], 0),
    future("@MBT", "Micro Bitcoin", &["MBT"], 0),
    future("@ETH", "Ether", &["ETH"], 2),
    future("@MET", "Micro Ether", &["MET"], 2),
    treasury("@ZT", "2-Year Treasury Note", &["ZT"], 256),
    treasury("@ZF", "5-Year Treasury Note", &["ZF"], 128),
    treasury("@ZN", "10-Year Treasury Note", &["ZN"], 64),
    treasury("@ZB", "30-Year Treasury Bond", &["ZB"], 32),
    grain("@ZC", "Corn", &["ZC", "CORN"], "USX", 2),
    grain("@ZW", "Chicago Wheat", &["ZW", "WHEAT"], "USX", 2),
    grain("@ZS", "Soybeans", &["ZS", "SOYBEANS"], "USX", 2),
    grain("@ZM", "Soybean Meal", &["ZM"], "USD", 1),
    grain("@ZL", "Soybean Oil", &["ZL"], "USX", 2),
];

/// The product `symbol` names: its continuous contract (`@ES`) or one of its months (`ESZ6`,
/// `ESZ26`), in any case.
pub fn find(symbol: &str) -> Option<&'static Contract> {
    let root = root_of(symbol)?;
    PRODUCTS
        .iter()
        .find(|product| product.symbol[1..].eq_ignore_ascii_case(root))
}

/// The product code of `symbol`, as it is written: `ES` of `@ES`, `ESZ6` and `ESZ26`, `6E` of
/// `6EM6`. `None` for text that names no contract.
pub fn root_of(symbol: &str) -> Option<&str> {
    let symbol = symbol.trim();
    if let Some(root) = symbol.strip_prefix('@') {
        return is_root(root).then_some(root);
    }
    let bytes = symbol.as_bytes();
    let digits = bytes
        .iter()
        .rev()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if !(1..=2).contains(&digits) || bytes.len() < digits + 2 {
        return None;
    }
    let month = bytes[bytes.len() - digits - 1].to_ascii_uppercase();
    if !MONTH_CODES.contains(&month) {
        return None;
    }
    let root = &symbol[..symbol.len() - digits - 1];
    is_root(root).then_some(root)
}

/// Whether `text` can be a product code: one to four letters and digits.
fn is_root(text: &str) -> bool {
    (1..=4).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// The products a search for `query` finds, in the list's order: by a code (`ES`, `MNQ`), another
/// ticker people type (`GOLD`) or the name.
pub fn matching(query: &str) -> impl Iterator<Item = &'static Contract> {
    let needle = super::search_text::normalize(query);
    PRODUCTS
        .iter()
        .filter(move |product| !needle.is_empty() && product.is_found_by(&needle))
}

/// Whether `symbol` is a product's continuous contract (`@ES`), not one of its months.
pub fn is_continuous(symbol: &str) -> bool {
    symbol.trim().starts_with('@')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_and_the_continuous_contract_name_one_product() {
        for symbol in ["@ES", "ESZ6", "esz6", "ESZ26", " ESH7 "] {
            assert_eq!(
                find(symbol).map(|c| c.name),
                Some("E-mini S&P 500"),
                "{symbol}"
            );
        }
        assert_eq!(find("6EM6").map(|c| c.name), Some("Euro FX"));
        assert_eq!(
            find("M2KU6").map(|c| c.name),
            Some("Micro E-mini Russell 2000")
        );
        assert_eq!(find("@MNQ").map(|c| c.decimals), Some(2));
    }

    #[test]
    fn a_product_is_found_by_its_code_and_its_name() {
        let found = |query| matching(query).map(|c| c.symbol).collect::<Vec<_>>();
        assert_eq!(found("mnq"), ["@MNQ"]);
        assert!(found("gold").contains(&"@GC") && found("gold").contains(&"@MGC"));
        assert!(found("nasdaq").contains(&"@NQ"));
        assert!(found("").is_empty());
    }

    #[test]
    fn text_that_names_no_contract_is_none() {
        for symbol in ["ES", "ESA6", "ESZ", "Z6", "@", "@TOOLONG", "ESZ123", "AAPL"] {
            assert_eq!(root_of(symbol), None, "{symbol}");
        }
        assert!(find("XXZ6").is_none());
    }

    #[test]
    fn credentials_printed_for_debugging_leave_the_secrets_out() {
        let login = TradovateCredentials {
            username: "trader".to_owned(),
            password: "pa55word".to_owned(),
            cid: "1234".to_owned(),
            secret: "s3cr3t".to_owned(),
            environment: TradovateEnvironment::Demo,
            device_id: "device".to_owned(),
        };
        let printed = format!("{login:?}");
        assert!(printed.contains("trader"), "{printed}");
        assert!(
            !printed.contains("pa55word") && !printed.contains("s3cr3t"),
            "{printed}"
        );
    }

    #[test]
    fn the_grains_keep_their_own_day_and_nothing_is_delayed() {
        assert_eq!(find("ZCZ6").unwrap().grid, Grid::Grains);
        assert_eq!(find("@ES").unwrap().grid, Grid::Globex);
        assert!(PRODUCTS.iter().all(|product| product.delay.is_none()));
        assert!(
            PRODUCTS
                .iter()
                .all(|product| product.symbol.starts_with('@'))
        );
    }
}
