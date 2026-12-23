//! The kept look an asset saved on a removed one opens on.

use crate::bubble_presets::keep::{keep_made, keep_own};
use crate::bubble_presets::{BubblePreset, opening_look, shipped};
use crate::config::AppConfig;
use crate::removed_looks::{PERPETUAL_LOOK, RETIRED_LOOK, is_removed_look, venue_look};

/// What the asset saved under `key` on the look `mine` now wears, when that
/// look was removed or `asks` for removed settings; `None` leaves it alone.
pub(super) fn replacement(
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
