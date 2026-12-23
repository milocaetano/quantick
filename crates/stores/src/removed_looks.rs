//! The bubble looks and settings quantick no longer draws, and what a saved
//! file still holding them opens as.
//!
//! A saved asset moves to the kept look of its venue once, keeping what is the
//! trader's; a file is copied aside before the first save over it, so nothing
//! this build left out is lost.

use std::path::{Path, PathBuf};

use quantick_sources::config::ProviderKind;
use toml::Value;

use crate::StoreError;
use crate::bubble_presets::{BubblePreset, RETIRED_LOOK, opening_look, shipped};
use crate::config::AppConfig;

/// The look every crypto venue opens on.
const CRYPTO_LOOK: &str = "Crypto default";
/// The look of the B3 mini index and of every other MetaTrader market.
const REGIONS_LOOK: &str = "mini index regions";
/// The removed look whose full dot size was the market's own scale.
const PERPETUAL_LOOK: &str = "Binance BTC perpetual spheres";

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

/// The consumption colour two removed looks shipped with: theirs, not the
/// trader's.
const REMOVED_LOOK_FRONT: [u8; 3] = [255, 246, 205];

/// Whether `name` is a shipped look that was removed; none is saved under it.
#[must_use]
pub fn is_removed_look(name: &str) -> bool {
    REMOVED_LOOKS.contains(&name)
}

/// The shipped look a market on `provider` opens on: a plugin or an unknown
/// venue takes the presets file's opening one.
fn venue_look(provider: Option<ProviderKind>) -> &'static str {
    match provider {
        Some(ProviderKind::Binance | ProviderKind::BinanceFutures | ProviderKind::Hyperliquid) => {
            CRYPTO_LOOK
        }
        Some(ProviderKind::MetaTrader) => REGIONS_LOOK,
        Some(ProviderKind::Plugin) | None => &shipped().active,
    }
}

/// The settings `look` (one preset's table) asks for that nothing draws any
/// more. Values that drew nothing before ask for nothing.
pub(crate) fn removed_settings(look: &Value) -> Vec<&'static str> {
    let Some(bubbles) = look.get("bubbles") else {
        return Vec::new();
    };
    let on = |key: &str| bubbles.get(key).and_then(Value::as_bool) == Some(true);
    let mark = bubbles.get("consumption_mark").and_then(Value::as_str);
    let trail = bubbles.get("trail_length");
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

/// Whether saving over a file with this `look` would drop something of it.
pub(crate) fn holds_removed(look: &Value) -> bool {
    let name = look.get("name").and_then(Value::as_str);
    let tick = look.get("tick_bubbles");
    name.is_some_and(|name| is_removed_look(name.trim()))
        || tick.is_some_and(|tick| tick.get("peak_spheres").is_some())
        || !removed_settings(look).is_empty()
}

/// `look` with what is the trader's in `mine`: the layers, the heat's
/// model, the tape's view, window and width, the burst rule, the display scale and the bubble colours.
/// The tick spheres stay `look`'s for the caller to decide.
pub(crate) fn keep_own(mut look: BubblePreset, mine: &BubblePreset) -> BubblePreset {
    let lane = &mine.live_lane;
    look.live_lane = quantick_orderflow::LiveLaneStyle {
        window: lane.window,
        width_share: lane.width_share,
        tape_only: lane.tape_only,
        enabled: lane.enabled,
        show_depth: lane.show_depth,
        show_aggressions: lane.show_aggressions,
        show_marks: lane.show_marks,
        bbo_lines: lane.bbo_lines,
        depth_time_averaging: lane.depth_time_averaging,
        old_tape_fold: lane.old_tape_fold,
        ..look.live_lane
    };
    look.volume_dot_ignore_opening_burst_in_scale = mine.volume_dot_ignore_opening_burst_in_scale;
    let own = &mine.bubbles;
    if !own.display_scale.is_identity() {
        look.bubbles.display_scale = own.display_scale;
    }
    look.bubbles.buy_color = own.buy_color;
    look.bubbles.sell_color = own.sell_color;
    look.bubbles.label_color = own.label_color;
    look.bubbles.front_color = own.front_color.filter(|&rgb| rgb != REMOVED_LOOK_FRONT);
    look
}

/// [`keep_own`] for a look the trader made: its sizes and palette are the
/// trader's too, and so are its tick spheres.
fn keep_made(look: BubblePreset, mine: &BubblePreset) -> BubblePreset {
    let mut look = keep_own(look, mine);
    look.palette = mine.palette;
    look.volume_dot_auto_full = mine.volume_dot_auto_full;
    look.volume_dot_full_quantity = mine.volume_dot_full_quantity;
    look.bubbles.min_radius = mine.bubbles.min_radius;
    look.bubbles.max_radius = mine.bubbles.max_radius;
    look.bubbles.label_min_radius = mine.bubbles.label_min_radius;
    look.bubbles.front_color = mine.bubbles.front_color;
    look.live_lane.radius_scale = mine.live_lane.radius_scale;
    look.tick_bubbles = mine.tick_bubbles;
    look
}

/// A look of the presets file that `asks` for removed settings: the opening
/// look under the trader's name, with the trader's values.
pub(crate) fn redraw_made_look(mine: &mut BubblePreset, asks: &[&'static str]) {
    let mut look = keep_made(opening_look(), mine);
    look.name.clone_from(&mine.name);
    tracing::info!(target: "quantick::app", schema_version = 1_u8,
        event_code = "BUBBLE_PRESET_REDRAWN", preset = mine.name.as_str(),
        from = asks.join(", "), to = shipped().active.as_str(),
        action = "keep_window_sizes_and_colours",
        "a saved bubble look asked for drawings that were removed; it now draws like a shipped one");
    *mine = look;
}

/// What the asset saved under `key` on the look `mine` now wears, when that
/// look was removed or `asks` for removed settings; `None` leaves it alone.
pub(crate) fn replacement(
    config: &AppConfig,
    key: &str,
    mine: &BubblePreset,
    asks: &[&'static str],
) -> Option<BubblePreset> {
    let removed = is_removed_look(&mine.name);
    if !removed && asks.is_empty() {
        return None;
    }
    let asset = config.asset_saved_under(key);
    let declared = asset.preset.as_deref().and_then(|name| shipped().get(name));
    let look = declared
        .or_else(|| shipped().get(venue_look(config.provider_saved_under(key))))
        .cloned()
        .unwrap_or_else(opening_look);
    let spheres = look.tick_bubbles;
    let mut worn = if removed {
        keep_own(look, mine)
    } else {
        keep_made(look, mine)
    };
    worn.tick_bubbles = if mine.name == RETIRED_LOOK {
        // Saved before spheres were a choice: absent is not one there.
        mine.tick_bubbles
            .or_else(|| spheres.filter(|_| asset.mode.is_some()))
    } else {
        mine.tick_bubbles
    };
    if mine.name == PERPETUAL_LOOK {
        worn.volume_dot_full_quantity = mine.volume_dot_full_quantity;
    }
    tracing::info!(target: "quantick::app", schema_version = 1_u8,
        event_code = "ASSET_BUBBLES_LOOK_REPLACED", asset = key,
        from = mine.name.as_str(), to = worn.name.as_str(), removed = asks.join(", "),
        action = "keep_view_and_display_scale",
        "a removed bubble look or drawing gave way to the look of the asset's venue");
    Some(worn)
}

/// Point every feed that declares a removed look at its venue's kept one.
/// [`RETIRED_LOOK`] keeps reading as the active look.
pub(crate) fn redirect_declared_looks(config: &mut AppConfig) {
    for feed in &mut config.feeds {
        let kept = venue_look(Some(feed.provider));
        let declared = feed.bubble_preset.iter_mut();
        for name in declared.chain(feed.symbol_bubble_presets.values_mut()) {
            if name == RETIRED_LOOK || !is_removed_look(name) {
                continue;
            }
            tracing::info!(target: "quantick::app", schema_version = 1_u8,
                event_code = "FEED_BUBBLE_PRESET_REPLACED", feed = feed.id.as_str(),
                from = name.as_str(), to = kept, action = "use_the_venue_look",
                "the feed config names a bubble look that was removed");
            kept.clone_into(name);
        }
    }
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
    crate::atomic_write::atomic_write(&copy, original).map_err(|error| {
        let copy = copy.display();
        StoreError::io(format!("no copy at {copy}, file left as it was"), error)
    })
}
