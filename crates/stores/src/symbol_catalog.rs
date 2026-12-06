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

    /// Why [`Self::remove`] would refuse `symbol` of feed `feed_id`, changing
    /// nothing: an unknown feed, a symbol it does not list, one the config
    /// ships ([`FeedConfig::ships`](crate::config::FeedConfig::ships), even
    /// when the sidecar also records it) or its last one, in that order.
    /// The one owner of that rule; the palette asks it before its own.
    ///
    /// # Errors
    /// The refusal, in the trader's words.
    pub fn check_remove(&self, feed_id: &str, symbol: &str) -> Result<(), String> {
        let shipped = (self.config.feed(feed_id)).is_some_and(|feed| feed.ships(symbol));
        let removal = if shipped {
            Err(SymbolEditRefusal::ShippedByConfig)
        } else {
            self.config.symbol_removal(feed_id, symbol)
        };
        removal.map_err(|refusal| refusal_message(self.config, refusal, feed_id, symbol))
    }

    /// Take a user-added `symbol` back out of feed `feed_id`'s catalog,
    /// unless [`Self::check_remove`] refuses. The sidecar is written even
    /// empty: an exported desk then says it has no additions.
    /// A catalog edit only: open tabs keep streaming it (the palette refuses
    /// this for a market a tab is on).
    ///
    /// # Errors
    /// The refusal; nothing changes in memory or on disk.
    pub fn remove(&mut self, feed_id: &str, symbol: &str) -> Result<(), String> {
        self.check_remove(feed_id, symbol)?;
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

    /// Whether the sidecar is on disk: asked before an addition that may be
    /// taken back, as one that created the file leaves none
    /// ([`Self::restore_absent_sidecar`]).
    #[must_use]
    pub fn sidecar_exists(&self) -> bool {
        self.path.exists()
    }

    /// Leave no sidecar, as before an addition that created it: the end of
    /// that addition's take-back, never of a plain removal, whose emptied
    /// file an export carries. A refused delete is logged and leaves the file.
    pub fn restore_absent_sidecar(&mut self) {
        if let Err(error) = symbols_file::clear(self.path) {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "SYMBOL_CATALOG_WRITE_FAILED",
                path = %self.path.display(),
                error = %error,
                action = "sidecar_kept",
                "cannot delete the added-symbols file"
            );
        }
    }
}

#[cfg(test)]
#[path = "symbol_catalog_tests.rs"]
mod tests;
