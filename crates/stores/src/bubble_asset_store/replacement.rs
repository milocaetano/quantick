//! The kept look an asset saved on a removed one opens on.

use crate::bubble_presets::keep::{keep_made, keep_own};
use crate::bubble_presets::{BubblePreset, opening_look, shipped};
use crate::config::AppConfig;
use crate::removed_looks::{PERPETUAL_LOOK, SavedLook, is_removed_look, venue_look};

/// What the asset saved under `key` on the look `mine` now wears, when that
/// look was removed or `saved` asks for removed settings; `None` leaves it alone.
pub(super) fn replacement(
    config: &AppConfig,
    key: &str,
    mine: &BubblePreset,
    saved: &SavedLook,
) -> Option<BubblePreset> {
    let removed = is_removed_look(&mine.name);
    if !removed && saved.asks.is_empty() {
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
        keep_own(look, mine, saved)
    } else {
        keep_made(look, mine, saved)
    };
    // A file leaves the spheres out both where none were chosen and where the
    // trader took them off, so an asset with none wears the look's, where a
    // fresh one would.
    worn.tick_bubbles = mine
        .tick_bubbles
        .or_else(|| spheres.filter(|_| asset.mode.is_some()));
    if mine.name == PERPETUAL_LOOK {
        worn.volume_dot_full_quantity = mine.volume_dot_full_quantity;
    }
    tracing::info!(target: "quantick::app", schema_version = 1_u8,
        event_code = "ASSET_BUBBLES_LOOK_REPLACED", asset = key,
        from = mine.name.as_str(), to = worn.name.as_str(), removed = saved.asks.join(", "),
        action = "keep_view_and_display_scale",
        "a removed bubble look or drawing gave way to the look of the asset's venue");
    Some(worn)
}
