//! What stays the trader's when a kept look takes the place of a removed one.

use super::{BubblePreset, opening_look, shipped};

/// The consumption colour two removed looks shipped with: theirs, not the
/// trader's.
const REMOVED_LOOK_FRONT: [u8; 3] = [255, 246, 205];

/// `look` with what is the trader's in `mine`: the layers, the heat's model,
/// the tape's view, window and width, the burst rule, the display scale and
/// the bubble colours.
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
pub(crate) fn keep_made(look: BubblePreset, mine: &BubblePreset) -> BubblePreset {
    let mut look = keep_own(look, mine);
    look.palette = mine.palette;
    look.volume_dot_auto_full = mine.volume_dot_auto_full;
    look.volume_dot_full_quantity = mine.volume_dot_full_quantity;
    look.bubbles.display_scale = mine.bubbles.display_scale;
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
