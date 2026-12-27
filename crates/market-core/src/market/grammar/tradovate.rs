//! Tradovate writes a contract month as its product, the month's letter and the year's last digit
//! (`ESZ6`, `6EM6`), and a product's continuous contract with an `@` (`@ES`), in capitals. Its
//! ids are filed upper-case.

use super::SymbolGrammar;
use crate::exchange::Market;
use crate::market::tradovate;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.to_uppercase()
    }

    /// The product a contract is of (`ES` of `ESZ6` and `@ES`), for its name and artwork.
    fn base_asset(&self, symbol: &str) -> String {
        let upper = symbol.to_uppercase();
        tradovate::root_of(&upper).unwrap_or(&upper).to_owned()
    }

    fn market(&self, _id: &str) -> Market {
        Market::Spot
    }
}
