//! Validated edits to the feed catalogue and its user-added sidecar.
use crate::{
    config::{AppConfig, SymbolEditRefusal},
    symbols_file,
};

/// The trader's words for `refusal` of an edit of `symbol` in feed `feed_id`.
fn refusal_message(
    config: &AppConfig,
    refusal: SymbolEditRefusal,
    feed_id: &str,
    symbol: &str,
) -> String {
    let feed = config.feed_name(feed_id);
    match refusal {
        SymbolEditRefusal::UnknownFeed => format!("{feed_id} is not a configured feed"),
        SymbolEditRefusal::AlreadyOffered => format!("{feed} already offers {symbol}"),
        SymbolEditRefusal::NotListed => format!("{feed} does not list {symbol}"),
        SymbolEditRefusal::LastSymbol => {
            format!("{symbol} is the last symbol {feed} offers; a feed keeps at least one")
        }
        // The palette's words for the same rule (`market_list::removal_refusal`).
        SymbolEditRefusal::ShippedByConfig => {
            format!("{symbol} comes from the config file; only a market you added can be removed")
        }
    }
}

/// The running config, the user's additions and their sidecar
/// ([`crate::symbols_file`]); the config file itself is never written.
pub struct SymbolCatalog<'a> {
    pub config: &'a mut AppConfig,
    pub added: &'a mut symbols_file::AddedSymbols,
    pub path: &'a std::path::Path,
}

impl SymbolCatalog<'_> {
    /// Put `symbol` in feed `feed_id`'s catalog and remember it across
    /// restarts. Reports whether the catalog took it.
    pub fn add(&mut self, feed_id: &str, symbol: &str) -> Result<(), String> {
        // Validate the whole config on a copy: a symbol joins every
        // cross-check, and persisting a refused one would break the next launch.
        let mut candidate = self.config.clone();
        if let Err(refusal) = candidate.add_symbol(feed_id, symbol) {
            return Err(refusal_message(self.config, refusal, feed_id, symbol));
        }
        candidate.validate()?;
        *self.config = candidate;
        self.added.add(feed_id, symbol);
        if let Err(error) = symbols_file::save(self.path, self.added) {
            // The catalog keeps it for this session either way.
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "SYMBOL_CATALOG_WRITE_FAILED",
                path = %self.path.display(),
                error = %error,
                action = "addition_is_session_only",
                "cannot write the added-symbols file"
            );
        }
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "SYMBOL_ADDED",
            feed = %feed_id,
            symbol = %symbol,
            path = %self.path.display(),
            action = "open_in_new_tab",
            "a symbol was added from the source picker"
        );
        Ok(())
    }

    /// Take a user-added `symbol` back out of feed `feed_id`'s catalog;
    /// refused for an unknown feed, a symbol it does not list, one the config
    /// file ships or its last one, in that order.
    /// A catalog edit only: open tabs keep streaming it (the palette refuses
    /// this for a market a tab is on).
    pub fn remove(&mut self, feed_id: &str, symbol: &str) -> Result<(), String> {
        let listed = self
            .config
            .feed(feed_id)
            .is_some_and(|feed| feed.symbols.iter().any(|offered| offered == symbol));
        if listed && !self.added.contains(feed_id, symbol) {
            let refusal = SymbolEditRefusal::ShippedByConfig;
            return Err(refusal_message(self.config, refusal, feed_id, symbol));
        }
        if let Err(refusal) = self.config.remove_symbol(feed_id, symbol) {
            return Err(refusal_message(self.config, refusal, feed_id, symbol));
        }
        self.added.remove(feed_id, symbol);
        if let Err(error) = symbols_file::save(self.path, self.added) {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "SYMBOL_CATALOG_WRITE_FAILED",
                path = %self.path.display(),
                error = %error,
                action = "removal_is_session_only",
                "cannot write the added-symbols file"
            );
        }
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "SYMBOL_REMOVED",
            feed = %feed_id,
            symbol = %symbol,
            path = %self.path.display(),
            action = "leave_open_tabs_alone",
            "a user-added symbol left the catalog"
        );
        Ok(())
    }
}

#[cfg(test)]
#[path = "symbol_catalog_tests.rs"]
mod tests;
