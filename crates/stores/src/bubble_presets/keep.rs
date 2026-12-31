//! What stays the trader's when a kept look takes the place of a removed one.

use quantick_orderflow::LiveLaneStyle;

use super::{BubblePreset, opening_look, shipped};
use crate::removed_looks::SavedLook;

/// The consumption colour two removed looks shipped with: theirs, not the
/// trader's.
const REMOVED_LOOK_FRONT: [u8; 3] = [255, 246, 205];

/// `mine`'s choices for the lane, drawn as `drawn` draws it. Every field is
/// named, so a new one does not build until it is given a side.
fn keep_lane(drawn: &LiveLaneStyle, mine: &LiveLaneStyle) -> LiveLaneStyle {
    LiveLaneStyle {
        // The trader's: what the lane shows, how wide and over which time.
        width_share: mine.width_share,
        window: mine.window,
        show_marks: mine.show_marks,
        enabled: mine.enabled,
        show_depth: mine.show_depth,
        show_aggressions: mine.show_aggressions,
        bbo_lines: mine.bbo_lines,
        tape_only: mine.tape_only,
        shut_by_drag: mine.shut_by_drag,
        set_by_hand: mine.set_by_hand,
        fold_market_closed: mine.fold_market_closed,
        old_tape_fold: mine.old_tape_fold,
        // His heat model, which no look pick changes either.
        depth_time_averaging: mine.depth_time_averaging,
        // The look's: how the lane draws.
        cluster_ms: drawn.cluster_ms,
        radius_scale: drawn.radius_scale,
        native_tape: drawn.native_tape,
        forward_book_preview: drawn.forward_book_preview,
        stable_size: drawn.stable_size,
        // The running view's, in no file.
        market_hold: mine.market_hold,
        drag_close: mine.drag_close,
    }
}

/// `look` with what is the trader's in `mine`: the palette, the lane's
/// choices ([`keep_lane`]), the burst rule, the bubble colours and the display
/// scale, when `saved` had one. The tick spheres stay `look`'s for the caller
/// to decide.
pub(crate) fn keep_own(
    mut look: BubblePreset,
    mine: &BubblePreset,
    saved: &SavedLook,
) -> BubblePreset {
    look.palette = mine.palette;
    look.live_lane = keep_lane(&look.live_lane, &mine.live_lane);
    look.volume_dot_ignore_opening_burst_in_scale = mine.volume_dot_ignore_opening_burst_in_scale;
    let own = &mine.bubbles;
    if saved.sized || !own.display_scale.is_identity() {
        look.bubbles.display_scale = own.display_scale;
    }
    look.bubbles.buy_color = own.buy_color;
    look.bubbles.sell_color = own.sell_color;
    look.bubbles.label_color = own.label_color;
    look.bubbles.front_color = own.front_color.filter(|&rgb| rgb != REMOVED_LOOK_FRONT);
    look
}

/// [`keep_own`] for a look the trader made: its sizes are the trader's too,
/// and so are its tick spheres.
pub(crate) fn keep_made(
    look: BubblePreset,
    mine: &BubblePreset,
    saved: &SavedLook,
) -> BubblePreset {
    let mut look = keep_own(look, mine, saved);
    look.volume_dot_auto_full = mine.volume_dot_auto_full;
    look.volume_dot_full_quantity = mine.volume_dot_full_quantity;
    look.bubbles.min_radius = mine.bubbles.min_radius;
    look.bubbles.max_radius = mine.bubbles.max_radius;
    look.bubbles.label_min_radius = mine.bubbles.label_min_radius;
    look.bubbles.front_color = mine.bubbles.front_color;
    look.tick_bubbles = mine.tick_bubbles;
    look
}

/// A look of the presets file `saved` asking for removed settings: the opening
/// look under the trader's name, with the trader's values.
pub(crate) fn redraw_made_look(mine: &mut BubblePreset, saved: &SavedLook) {
    let mut look = keep_made(opening_look(), mine, saved);
    look.name.clone_from(&mine.name);
    tracing::info!(target: "quantick::app", schema_version = 1_u8,
        event_code = "BUBBLE_PRESET_REDRAWN", preset = mine.name.as_str(),
        from = saved.asks.join(", "), to = shipped().active.as_str(),
        action = "keep_window_sizes_and_colours",
        "a saved bubble look asked for drawings that were removed; it now draws like a shipped one");
    *mine = look;
}
