//! Trade notes: a short written note for a trade, under the trade's name.
//!
//! Quantick keeps them and answers `plugin.storage.read`, `.write`, `.change` and
//! `.delete` for them. No order, lock or price reads one.

use quantick_plugin_api::plugin::Plugin;
use quantick_plugin_api::storage::Storage;

/// This plugin, as quantick lists it.
pub const PLUGIN: Plugin = Plugin::new("trade-notes", "Trade notes", env!("CARGO_PKG_VERSION"))
    .storage(Storage {
        one: "trade note",
        refuses,
    });

/// The most characters of a note: it is a short one.
const NOTE_CHARS: usize = 500;

fn refuses(trade: &str, note: &str) -> Option<String> {
    let wordless = |text: &str| !text.chars().any(char::is_alphanumeric);
    let long = note.chars().count();
    if wordless(trade) {
        Some("the key names the trade, such as `WINZ26 2026-12-28 10:04`".to_owned())
    } else if wordless(note) {
        Some("the note has no words; delete it to take it away".to_owned())
    } else if long > NOTE_CHARS {
        Some(format!(
            "the note has {long} characters, and at most {NOTE_CHARS} fit"
        ))
    } else {
        None
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
