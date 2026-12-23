//! The bubble looks and settings quantick no longer draws, and what a saved
//! file still holding them opens as.
//!
//! A saved asset moves to the kept look of its venue once, keeping what is the
//! trader's; a file is copied aside before the first save over it, so nothing
//! this build left out is lost.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use quantick_sources::config::ProviderKind;
use toml::Value;

use crate::StoreError;

/// The look every asset once opened on: its bubbles regrouped while a bar
/// formed. A file written then never stated a choice of tick spheres.
pub(crate) const RETIRED_LOOK: &str = "default";

/// The look every crypto venue opens on.
const CRYPTO_LOOK: &str = "Crypto default";
/// The look of the B3 mini index and of every other MetaTrader market, and the
/// one the presets file opens on.
const REGIONS_LOOK: &str = "mini index regions";
/// The removed look whose full dot size was the market's own scale.
pub(crate) const PERPETUAL_LOOK: &str = "Binance BTC perpetual spheres";

const REMOVED_LOOKS: [&str; 9] = [
    RETIRED_LOOK,
    "Binance BTC Spot spheres",
    PERPETUAL_LOOK,
    "mini index sweeps",
    "dense tape",
    "dense tape btc",
    "3d spheres",
    "consumption focus",
    "live lane pie",
];

/// Whether `name` is a shipped look that was removed; none is saved under it.
#[must_use]
pub fn is_removed_look(name: &str) -> bool {
    REMOVED_LOOKS.contains(&name)
}

/// The shipped look a market on `provider` opens on: a plugin or an unknown
/// venue takes the presets file's opening one.
pub(crate) fn venue_look(provider: Option<ProviderKind>) -> &'static str {
    match provider {
        Some(ProviderKind::Binance | ProviderKind::BinanceFutures | ProviderKind::Hyperliquid) => {
            CRYPTO_LOOK
        }
        Some(ProviderKind::MetaTrader | ProviderKind::Plugin) | None => REGIONS_LOOK,
    }
}

/// The settings `look` (one preset's table) asks for that nothing draws any
/// more. Values that drew nothing before ask for nothing.
fn removed_settings(look: &Value) -> Vec<&'static str> {
    let bubble = |key: &str| look.get("bubbles")?.get(key);
    let on = |key: &str| bubble(key).and_then(Value::as_bool) == Some(true);
    let mark = bubble("consumption_mark").and_then(Value::as_str);
    let trail = bubble("trail_length");
    let trail = trail.and_then(|length| {
        length
            .as_float()
            .or_else(|| length.as_integer().map(|length| length as f64))
    });
    let tick = look.get("tick_bubbles");
    let scale = tick.map(|tick| tick.get("reference_mode").and_then(Value::as_str));
    [
        (
            "tick_bubbles.reference_mode",
            scale.is_some_and(|scale| scale != Some("visible_max")),
        ),
        ("consumption_mark", mark.is_some_and(|mark| mark != "crown")),
        ("show_impact_ring", on("show_impact_ring")),
        ("trail_length", trail.is_some_and(|length| length > 0.0)),
        ("hollow_small_buys", on("hollow_small_buys")),
    ]
    .into_iter()
    .filter_map(|(key, asked)| asked.then_some(key))
    .collect()
}

/// What the table of a saved look says that its parsed values do not.
#[derive(Debug, Default, Clone)]
pub(crate) struct SavedLook {
    /// Its [`removed_settings`].
    pub asks: Vec<&'static str>,
    /// It holds a bubble display scale. A save leaves the scale out when both
    /// sides are 1.0, so without one the trader's 1.0 reads as never set.
    pub sized: bool,
}

impl SavedLook {
    pub(crate) fn of(look: &Value) -> Self {
        let bubbles = look.get("bubbles");
        Self {
            asks: removed_settings(look),
            sized: bubbles.is_some_and(|bubbles| bubbles.get("display_scale").is_some()),
        }
    }
}

/// Whether saving over a file with this `look` would drop something of it.
pub(crate) fn holds_removed(look: &Value) -> bool {
    let name = look.get("name").and_then(Value::as_str);
    let tick = look.get("tick_bubbles");
    name.is_some_and(|name| is_removed_look(name.trim()))
        || tick.is_some_and(|tick| tick.get("peak_spheres").is_some())
        || !removed_settings(look).is_empty()
}

/// Where the copy of `path` from before the first save over it stays.
fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".before-removed-looks");
    path.with_file_name(name)
}

/// Copy `path` aside once; an earlier copy is never written over.
///
/// # Errors
///
/// The copy could not be made: the caller must then leave `path` as it is.
pub(crate) fn back_up(path: &Path) -> Result<(), StoreError> {
    let copy = backup_path(path);
    if copy.is_file() {
        return Ok(());
    }
    let original = match std::fs::read(path) {
        Ok(original) => original,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(StoreError::io(path.display().to_string(), error)),
    };
    keep_copy(&copy, &original).map_err(|error| {
        let copy = copy.display();
        StoreError::io(format!("no copy at {copy}, file left as it was"), error)
    })
}

/// Install `original` at `copy` whole, unless a file is there already: another
/// program may make the copy and save over the original between this one
/// looking for the copy and making it.
fn keep_copy(copy: &Path, original: &[u8]) -> std::io::Result<()> {
    use quantick_workspace::durable_file::write_synced;
    static STAGED: AtomicU32 = AtomicU32::new(0);
    crate::versioned_store::guard(copy)?;
    let mut staged = copy.as_os_str().to_os_string();
    let nth = STAGED.fetch_add(1, Ordering::Relaxed);
    staged.push(format!(".{}-{nth}.tmp", std::process::id()));
    let staged = PathBuf::from(staged);
    // A link, unlike a rename, never replaces what is there.
    let linked = write_synced(&staged, original).and_then(|()| std::fs::hard_link(&staged, copy));
    let _ = std::fs::remove_file(&staged);
    let linked = linked.or_else(|error| {
        if copy.exists() {
            return Err(error);
        }
        // A disk without links: create it in place, still never over another.
        create_new(copy, original)
    });
    // Whoever made it, a file there is the copy.
    linked.or_else(|error| if copy.is_file() { Ok(()) } else { Err(error) })
}

/// Write `original` to `copy`, which must not exist; a write that fails
/// leaves nothing behind.
fn create_new(copy: &Path, original: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create_new(copy)?;
    file.write_all(original)
        .and_then(|()| file.sync_all())
        .inspect_err(|_| {
            let _ = std::fs::remove_file(copy);
        })
}

#[cfg(test)]
#[path = "removed_looks_tests.rs"]
mod removed_looks_tests;
