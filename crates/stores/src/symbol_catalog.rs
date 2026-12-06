//! Validated edits to the feed catalogue and its user-added sidecar.
use crate::{config::AppConfig, symbols_file};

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
        if !candidate.add_symbol(feed_id, symbol) {
            return Err(format!(
                "{} already offers {symbol}",
                self.config.feed_name(feed_id)
            ));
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
    /// refused when the feed does not list it. A catalog edit only: open tabs
    /// keep streaming it (the palette refuses this for a market a tab is on).
    pub fn remove(&mut self, feed_id: &str, symbol: &str) -> Result<(), String> {
        if !self.config.remove_symbol(feed_id, symbol) {
            let feed = self.config.feed_name(feed_id);
            return Err(format!("{feed} does not list {symbol}"));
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
