//! Validated edits to the feed catalogue and its user-added sidecar.
use crate::StoreError;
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

/// Why a catalog edit changed nothing, in the trader's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogRefusal {
    /// The edit breaks a catalog rule: retrying it is refused again.
    Rule(String),
    /// The sidecar could not be written, so the edit would not outlive the
    /// session: retrying it may land once saving works.
    WriteFailed(String),
    /// The session writes no store (set once at launch): retrying it never
    /// lands in this session.
    WritesRefused(String),
}

impl std::fmt::Display for CatalogRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Rule(reason) | Self::WriteFailed(reason) | Self::WritesRefused(reason)) = self;
        f.write_str(reason)
    }
}

impl From<CatalogRefusal> for String {
    fn from(refusal: CatalogRefusal) -> Self {
        refusal.to_string()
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
    /// restarts: the sidecar is written first, and the catalog takes the
    /// symbol only once it holds.
    ///
    /// # Errors
    /// The catalog's rule, or the sidecar write; nothing changes in memory
    /// or on disk.
    pub fn add(&mut self, feed_id: &str, symbol: &str) -> Result<(), CatalogRefusal> {
        // Validate the whole config on a copy: a symbol joins every
        // cross-check, and persisting a refused one would break the next launch.
        let mut candidate = self.config.clone();
        if let Err(refusal) = candidate.add_symbol(feed_id, symbol) {
            let message = refusal_message(self.config, refusal, feed_id, symbol);
            return Err(CatalogRefusal::Rule(message));
        }
        candidate
            .validate()
            .map_err(|error| CatalogRefusal::Rule(error.to_string()))?;
        let mut added = self.added.clone();
        added.add(feed_id, symbol);
        self.save(&added, symbol, "addition_refused")?;
        *self.config = candidate;
        *self.added = added;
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

    /// Keep `symbol` of feed `feed_id` as the market opened last. A file that
    /// cannot be written costs only the memory of it, and is logged.
    pub fn remember_opened(&mut self, feed_id: &str, symbol: &str) {
        let mut added = self.added.clone();
        let changed = added.remember_opened(feed_id, symbol);
        if changed && self.save(&added, symbol, "open_not_remembered").is_ok() {
            *self.added = added;
        }
    }

    /// Why [`Self::remove`] would refuse `symbol` of feed `feed_id`, changing
    /// nothing: an unknown feed, a symbol it does not list, one the config
    /// ships ([`FeedConfig::ships`](crate::config::FeedConfig::ships), even
    /// when the sidecar also records it), its last one, or one without which
    /// the config would not load again, in that order. The one owner of
    /// that rule; the palette asks it before its own.
    ///
    /// # Errors
    /// The refusal, in the trader's words.
    pub fn check_remove(&self, feed_id: &str, symbol: &str) -> Result<(), StoreError> {
        self.without(feed_id, symbol).map(|_| ())
    }

    /// The config with `symbol` taken out of feed `feed_id`, or the refusal
    /// [`Self::check_remove`] answers.
    fn without(&self, feed_id: &str, symbol: &str) -> Result<AppConfig, StoreError> {
        let shipped = (self.config.feed(feed_id)).is_some_and(|feed| feed.ships(symbol));
        let mut candidate = self.config.clone();
        let removal = if shipped {
            Err(SymbolEditRefusal::ShippedByConfig)
        } else {
            candidate.remove_symbol(feed_id, symbol)
        };
        removal.map_err(|refusal| {
            StoreError::Refused(refusal_message(self.config, refusal, feed_id, symbol))
        })?;
        // This launch may have opened on the symbol, but the next one opens on
        // the market the file declares: that is the config that must load.
        let next_launch = candidate.as_declared();
        next_launch.validate()?;
        let opened_on_it = candidate.default_feed == feed_id && candidate.default_symbol == symbol;
        Ok(if opened_on_it { next_launch } else { candidate })
    }

    /// Take a user-added `symbol` back out of feed `feed_id`'s catalog,
    /// unless [`Self::check_remove`] refuses. The sidecar is written first,
    /// even empty: an exported desk then says it has no additions.
    /// A catalog edit only: open tabs keep streaming it (the palette refuses
    /// this for a market a tab is on).
    ///
    /// # Errors
    /// The refusal, or the sidecar write; nothing changes in memory or on
    /// disk.
    pub fn remove(&mut self, feed_id: &str, symbol: &str) -> Result<(), CatalogRefusal> {
        let candidate = self
            .without(feed_id, symbol)
            .map_err(|error| CatalogRefusal::Rule(error.to_string()))?;
        let mut added = self.added.clone();
        added.remove(feed_id, symbol);
        self.save(&added, symbol, "removal_refused")?;
        *self.config = candidate;
        *self.added = added;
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

    /// Write `added` as the sidecar before an edit of `symbol` takes effect;
    /// a failure, logged with `action`, refuses that edit.
    fn save(
        &self,
        added: &symbols_file::AddedSymbols,
        symbol: &str,
        action: &str,
    ) -> Result<(), CatalogRefusal> {
        symbols_file::save(self.path, added).map_err(|error| {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "SYMBOL_CATALOG_WRITE_FAILED",
                path = %self.path.display(),
                error = %error,
                action = %action,
                "cannot write the added-symbols file"
            );
            let reason = format!(
                "{symbol} is unchanged: the added-symbols file cannot be written ({error})"
            );
            match error {
                StoreError::Refused(_) => CatalogRefusal::WritesRefused(reason),
                _ => CatalogRefusal::WriteFailed(reason),
            }
        })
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
