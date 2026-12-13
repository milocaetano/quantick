//! Which contract follows which (`contract_rolls`): only the config knows a
//! venue's calendar, so no symbol or expiry rule lives in code.

use super::FeedConfig;
use crate::StoreError;

impl FeedConfig {
    /// The contract this feed's config says follows `symbol`.
    #[must_use]
    pub fn next_contract(&self, symbol: &str) -> Option<&str> {
        self.contract_rolls.get(symbol).map(String::as_str)
    }

    /// Validates keys name an offered symbol. A target the feed does not offer is
    /// answered at the roll: the symbols sidecar can take one away at any time.
    pub(super) fn validate_contract_rolls(&self) -> Result<(), StoreError> {
        for (symbol, next) in &self.contract_rolls {
            if !self.symbols.contains(symbol) {
                return Err(StoreError::invalid(format!(
                    "feed '{}' rolls symbol '{symbol}', which it does not offer",
                    self.id
                )));
            }
            if next.trim().is_empty() {
                return Err(StoreError::invalid(format!(
                    "feed '{}' rolls symbol '{symbol}' to an empty contract",
                    self.id
                )));
            }
            if next == symbol {
                return Err(StoreError::invalid(format!(
                    "feed '{}' rolls symbol '{symbol}' to itself",
                    self.id
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "contract_rolls_tests.rs"]
mod contract_rolls_tests;
