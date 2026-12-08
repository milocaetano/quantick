//! `quantick-symbols.toml` — instruments the user added from the UI.
//!
//! A sidecar, so the hand-written `quantick.toml` is never rewritten; deleting
//! it loses the additions and nothing else. A versioned TOML (override with
//! `QUANTICK_SYMBOLS`), read once at startup, written when the set changes;
//! an unknown version or an unreadable file is set aside
//! ([`crate::versioned_store`]) and starts empty.

use std::collections::BTreeMap;

use quantick_workspace::write_refusal::{WritesRefused, guard_write};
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
}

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

    pub fn entries(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.feeds
            .iter()
            .map(|(feed, symbols)| (feed.as_str(), symbols.as_slice()))
    }
}

/// The bundle section gate: why `text` is not an added-symbols file.
pub fn validate(text: &str) -> Result<(), String> {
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

/// Why [`save`] wrote nothing: the session refuses every store write, or
/// this write failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// The session writes no store; retrying never lands.
    Refused(WritesRefused),
    /// The write itself failed, in the error's words.
    Failed(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(refused) => refused.fmt(f),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

/// Write the added symbols, header and all.
///
/// # Errors
///
/// The session's refusal, or what went wrong, for the caller to surface with
/// the path.
pub fn save(path: &std::path::Path, added: &AddedSymbols) -> Result<(), SaveError> {
    guard_write(path).map_err(SaveError::Refused)?;
    let file = AddedSymbols {
        version: FORMAT_VERSION,
        feeds: added.feeds.clone(),
    };
    let failed = |error: &dyn std::fmt::Display| SaveError::Failed(error.to_string());
    let body = toml::to_string_pretty(&file).map_err(|error| failed(&error))?;
    crate::atomic_write::atomic_write(path, format!("{HEADER}\n{body}"))
        .map_err(|error| failed(&error))
}

/// Leave no file at `path`, through the store write gate: a missing file
/// loads as the empty set.
///
/// # Errors
///
/// What went wrong, for the caller to surface with the path.
pub(crate) fn clear(path: &std::path::Path) -> Result<(), String> {
    crate::versioned_store::guard(path).map_err(|error| error.to_string())?;
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A per-thread scratch file for `name`, shared with `symbols_file_tests`.
    pub(super) fn scratch(name: &str) -> PathBuf {
        crate::scratch::thread_dir("symbols").join(format!("{name}.toml"))
    }

    #[test]
    fn adding_is_idempotent_and_ordered_by_when_it_happened() {
        let mut added = AddedSymbols::default();
        assert!(added.add("mt", "WINQ26"));
        assert!(added.add("mt", "WDOZ25"));
        assert!(
            !added.add("mt", "WINQ26"),
            "the same symbol twice records once"
        );
        assert_eq!(added.for_feed("mt"), ["WINQ26", "WDOZ25"]);
        assert!(added.contains("mt", "WDOZ25"));
        assert!(!added.contains("mt", "NOPE"));
        assert!(added.for_feed("other").is_empty());
    }

    #[test]
    fn removing_forgets_the_symbol_and_the_feed_when_it_empties() {
        let mut added = AddedSymbols::default();
        added.add("mt", "WINQ26");
        added.add("mt", "WDOZ25");

        assert!(added.remove("mt", "WINQ26"));
        assert_eq!(added.for_feed("mt"), ["WDOZ25"]);
        assert!(!added.remove("mt", "WINQ26"), "gone stays gone");

        assert!(added.remove("mt", "WDOZ25"));
        assert!(
            added.entries().next().is_none(),
            "a feed with nothing added leaves no entry behind"
        );
    }

    #[test]
    fn a_round_trip_keeps_every_addition_and_the_file_explains_itself() {
        let path = scratch("round-trip");
        let _ = std::fs::remove_file(&path);
        let mut added = AddedSymbols::default();
        added.add("metatrader-b3", "WINQ26");
        added.add("binance", "SOLUSDT");

        save(&path, &added).expect("the scratch file is writable");

        let text = std::fs::read_to_string(&path).expect("the file was written");
        assert!(
            text.starts_with("# quantick"),
            "the file says what it is: {text}"
        );
        assert!(
            text.contains("Deleting this file"),
            "and that it is safe to delete: {text}"
        );
        assert_eq!(load(&path), {
            let mut expected = added.clone();
            expected.version = FORMAT_VERSION;
            expected
        });
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_missing_or_unusable_file_starts_empty_and_is_kept() {
        let missing = scratch("missing");
        let _ = std::fs::remove_file(&missing);
        assert_eq!(load(&missing), AddedSymbols::default());

        crate::versioned_store::fixture::assert_kept_through_a_save(
            &scratch("broken"),
            |path| assert_eq!(load(path), AddedSymbols::default()),
            |path| save(path, &AddedSymbols::default()).unwrap(),
        );
    }
}

#[cfg(test)]
#[path = "symbols_file_tests.rs"]
mod symbols_file_tests;
