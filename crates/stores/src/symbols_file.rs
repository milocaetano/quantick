//! `quantick-symbols.toml` — instruments the user added from the UI.
//!
//! A sidecar, so the hand-written `quantick.toml` is never rewritten; deleting
//! it loses the additions and nothing else. A versioned TOML (override with
//! `QUANTICK_SYMBOLS`), read once at startup, written when the set changes;
//! an unknown version or an unreadable file starts empty and says so.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// In the durable cockpit home.
pub const SYMBOLS_FILE: &str = "quantick-symbols.toml";
/// Bumped on breaking layout changes; unknown versions start empty.
const FORMAT_VERSION: u32 = 1;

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
    let added: AddedSymbols = toml::from_str(text).map_err(|error| error.to_string())?;
    if added.version == FORMAT_VERSION {
        Ok(())
    } else {
        Err(format!(
            "added-symbols format version {} (this build reads {FORMAT_VERSION})",
            added.version
        ))
    }
}

/// Load the added symbols; empty when missing, unreadable or from an unknown
/// version (reported, never half-read).
#[must_use]
pub fn load(path: &std::path::Path) -> AddedSymbols {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        // No file is normal; any other read failure is reported.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return AddedSymbols::default();
        }
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "SYMBOL_CATALOG_UNREADABLE",
                path = %path.display(),
                error = %error,
                action = "starting_empty",
                "cannot open the added-symbols file"
            );
            return AddedSymbols::default();
        }
    };
    match toml::from_str::<AddedSymbols>(&text) {
        Ok(added) if added.version == FORMAT_VERSION => added,
        Ok(added) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "SYMBOL_CATALOG_VERSION",
                path = %path.display(),
                version = added.version,
                action = "starting_empty",
                "added-symbols file is from an unknown version"
            );
            AddedSymbols::default()
        }
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "SYMBOL_CATALOG_UNREADABLE",
                path = %path.display(),
                error = %error,
                action = "starting_empty",
                "cannot read the added-symbols file"
            );
            AddedSymbols::default()
        }
    }
}

/// Write the added symbols, header and all.
///
/// # Errors
///
/// What went wrong, for the caller to surface with the path.
pub fn save(path: &std::path::Path, added: &AddedSymbols) -> Result<(), String> {
    quantick_workspace::write_refusal::guard_write(path)?;
    let file = AddedSymbols {
        version: FORMAT_VERSION,
        feeds: added.feeds.clone(),
    };
    let body = toml::to_string_pretty(&file).map_err(|error| error.to_string())?;
    // Temp sibling + rename, so a crash never leaves a half file.
    let temp = path.with_extension("toml.tmp");
    let text = format!("{HEADER}\n{body}");
    std::fs::write(&temp, text)
        .and_then(|()| std::fs::rename(&temp, path))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temp);
            error.to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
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
    fn a_missing_or_unreadable_file_starts_empty_rather_than_failing() {
        let missing = scratch("missing");
        let _ = std::fs::remove_file(&missing);
        assert_eq!(load(&missing), AddedSymbols::default());

        let broken = scratch("broken");
        std::fs::write(&broken, "this is not toml {{{").expect("write");
        assert_eq!(
            load(&broken),
            AddedSymbols::default(),
            "a corrupt sidecar costs the additions, never the launch"
        );
        let _ = std::fs::remove_file(&broken);
    }

    #[test]
    fn a_file_from_another_version_starts_empty() {
        let path = scratch("version");
        std::fs::write(&path, "version = 99\n[feeds]\nmt = [\"WINQ26\"]\n").expect("write");
        assert_eq!(load(&path), AddedSymbols::default());
        let _ = std::fs::remove_file(&path);
    }

    /// (b) The point of writing it: the next launch has it. Proven without
    /// restarting, by loading a config through the same path `load` uses.
    #[test]
    fn a_recorded_symbol_is_in_the_catalog_on_the_next_load() {
        let path = scratch("reload");
        let _ = std::fs::remove_file(&path);
        let mut added = AddedSymbols::default();
        added.add("binance", "WINQ26");
        save(&path, &added).expect("the scratch file is writable");

        let reloaded = load(&path);
        let mut config = crate::config::AppConfig {
            default_feed: "binance".to_owned(),
            default_symbol: "TESTUSDT".to_owned(),
            feeds: vec![crate::config::FeedConfig::new(
                "binance",
                "Binance",
                crate::config::ProviderKind::Binance,
                &["TESTUSDT", "ETHUSDT"],
            )],
            metatrader: Default::default(),
            broker: Default::default(),
            paper: Default::default(),
            deals: Default::default(),
            history: Default::default(),
        };
        config.merge_added_symbols(&reloaded);

        assert!(
            config
                .feed("binance")
                .expect("the feed")
                .symbols
                .iter()
                .any(|symbol| symbol == "WINQ26"),
            "a restart finds the contract the user added"
        );
        assert!(config.validate().is_ok(), "and the merged catalog is valid");
        let _ = std::fs::remove_file(&path);
    }
}
