//! `quantick-symbols.toml` — instruments the user added from the UI.
//!
//! A sidecar, so the hand-written `quantick.toml` is never rewritten; deleting
//! it loses the additions and nothing else. A versioned TOML (override with
//! `QUANTICK_SYMBOLS`), read once at startup, written when the set changes;
//! an unknown version or an unreadable file is set aside
//! ([`crate::versioned_store`]) and starts empty.

use crate::StoreError;
use std::collections::BTreeMap;

use quantick_workspace::write_refusal::guard_write;
use serde::{Deserialize, Serialize};

use crate::versioned_store;

/// In the durable cockpit home.
pub const SYMBOLS_FILE: &str = "quantick-symbols.toml";
/// Bumped on breaking layout changes; unknown versions start empty.
const FORMAT_VERSION: u32 = 1;
pub(crate) const FORMAT: versioned_store::Format = versioned_store::Format::only(FORMAT_VERSION);

const HEADER: &str = "\
# quantick — symbols added from the app's source picker.
#
# Written by quantick, not by hand: your own quantick.toml is never modified.
# Each entry adds one instrument to a feed's catalog, on top of what the
# config already lists. Deleting this file loses these additions and nothing
# else — the shipped catalog is untouched by it.
#
# Typical use: a dated B3 contract (WINQ26, WDOZ25) that replaces the previous
# one every couple of months.
";

/// Symbols the user added, by feed id, each feed's in the order added (the
/// order the picker shows after the config's own list).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedSymbols {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    feeds: BTreeMap<String, Vec<String>>,
    /// `(feed, symbol)` of the markets opened lately, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    opened: Vec<(String, String)>,
}

/// The most opened markets remembered.
const OPENED_LIMIT: usize = 8;

impl AddedSymbols {
    /// Oldest first.
    #[must_use]
    pub fn for_feed(&self, feed_id: &str) -> &[String] {
        self.feeds.get(feed_id).map_or(&[], Vec::as_slice)
    }

    /// Whether the user added `symbol` for `feed_id`, which makes it removable.
    #[must_use]
    pub fn contains(&self, feed_id: &str, symbol: &str) -> bool {
        self.for_feed(feed_id).iter().any(|s| s == symbol)
    }

    /// Record `symbol` for `feed_id`. `false` when it was already recorded.
    pub fn add(&mut self, feed_id: &str, symbol: &str) -> bool {
        let list = self.feeds.entry(feed_id.to_owned()).or_default();
        if list.iter().any(|s| s == symbol) {
            return false;
        }
        list.push(symbol.to_owned());
        true
    }

    /// Forget `symbol` for `feed_id`. `false` when it was not recorded.
    pub fn remove(&mut self, feed_id: &str, symbol: &str) -> bool {
        let Some(list) = self.feeds.get_mut(feed_id) else {
            return false;
        };
        let before = list.len();
        list.retain(|s| s != symbol);
        let removed = list.len() != before;
        if list.is_empty() {
            self.feeds.remove(feed_id);
        }
        removed
    }

    /// The markets opened lately, newest first.
    #[must_use]
    pub fn opened(&self) -> &[(String, String)] {
        &self.opened
    }

    /// Put `symbol` of `feed_id` first among the opened. `false` when it
    /// already was.
    pub fn remember_opened(&mut self, feed_id: &str, symbol: &str) -> bool {
        let market = (feed_id.to_owned(), symbol.to_owned());
        if self.opened.first() == Some(&market) {
            return false;
        }
        self.opened.retain(|seen| *seen != market);
        self.opened.insert(0, market);
        self.opened.truncate(OPENED_LIMIT);
        true
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.feeds
            .iter()
            .map(|(feed, symbols)| (feed.as_str(), symbols.as_slice()))
    }
}

/// The bundle section gate: why `text` is not an added-symbols file.
pub fn validate(text: &str) -> Result<(), StoreError> {
    versioned_store::validate::<AddedSymbols>(text, &FORMAT, "added-symbols")
}

/// Load the added symbols; empty when missing, unreadable or from an unknown
/// version, which is set aside first (reported, never half-read).
#[must_use]
pub fn load(path: &std::path::Path) -> AddedSymbols {
    let parse = |text: &str| versioned_store::parse_versioned(text, &FORMAT);
    versioned_store::open(path, "Added symbols", parse)
        .loaded()
        .unwrap_or_default()
}

/// Write the added symbols, header and all.
///
/// # Errors
///
/// [`StoreError::Refused`] when the session writes no store (retrying never
/// lands), otherwise what went wrong, for the caller to surface with the path.
pub fn save(path: &std::path::Path, added: &AddedSymbols) -> Result<(), StoreError> {
    guard_write(path)?;
    let file = AddedSymbols {
        version: FORMAT_VERSION,
        feeds: added.feeds.clone(),
        opened: added.opened.clone(),
    };
    let body = toml::to_string_pretty(&file).map_err(StoreError::parse)?;
    Ok(crate::atomic_write::atomic_write(
        path,
        format!("{HEADER}\n{body}"),
    )?)
}

/// Leave no file at `path`, through the store write gate: a missing file
/// loads as the empty set.
///
/// # Errors
///
/// What went wrong, for the caller to surface with the path.
pub(crate) fn clear(path: &std::path::Path) -> Result<(), StoreError> {
    crate::versioned_store::guard(path)?;
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "symbols_file_inline_tests.rs"]
mod symbols_file_inline_tests;

#[cfg(test)]
#[path = "symbols_file_tests.rs"]
mod symbols_file_tests;
