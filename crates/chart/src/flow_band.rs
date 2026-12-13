//! The order-flow pane's identity: the band across its top, the frame around it,
//! one header per chart side under the band and the divider between the sides.
//! Where each stands, what each says and what a narrow pane gives up; the window
//! only paints the result.

use quantick_orderflow::{
    LaneView, LaneWindow, lane_window_label, lane_window_options, lane_window_pick,
    same_lane_window,
};

use crate::flow_geometry::FlowRect;
use crate::pane_header::{
    CAPSULE_FRAME_X_PX, Capsule, CapsuleSide, FlowHeaderState, LayerGlyph, item_px,
};

pub const BAND_HEIGHT_PX: f32 = 26.0;
/// A side header's height, its closing rule included.
pub const SIDE_HEADER_HEIGHT_PX: f32 = 28.0;
/// The frame's thickness on the pane's left, right and bottom; the band closes its top.
pub const FRAME_PX: f32 = 3.0;
/// What a side header keeps clear at its left and right ends, and between items.
pub const SIDE_PAD_LEFT_PX: f32 = 10.0;
pub const SIDE_PAD_RIGHT_PX: f32 = 8.0;
pub const SIDE_GAP_PX: f32 = 7.0;
/// The second header's left end, clear of the divider standing on its edge.
pub const SECOND_SIDE_PAD_LEFT_PX: f32 = 14.0;
/// A docked capsule's slots: lower than a floating capsule's, to sit in its header.
pub const DOCKED_SLOT_HEIGHT_PX: f32 = 18.0;
/// A capsule docked in a header: one row of slots and its 1 px border.
pub const DOCKED_CAPSULE_HEIGHT_PX: f32 = DOCKED_SLOT_HEIGHT_PX + 2.0;
pub const DIVIDER_WIDTH_PX: f32 = 4.0;
/// The grip's three dots: their side, and the distance from one to the next.
pub const GRIP_DOT_PX: f32 = 2.0;
const GRIP_PITCH_PX: f32 = 5.0;

/// What the window selector's tooltip says it does.
pub const WINDOW_SELECTOR_HINT: &str = "How much market time the tape shows";
pub const WINDOW_SELECTOR_NAME: &str = "Tape window";

/// A flow pane's area, carved: the band, the row of side headers under it and the
/// chart inside the frame. A pane too short for its chrome spends what it has on
/// the chrome, top down, and never inverts a box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowPaneLayout {
    pub band: FlowRect,
    pub side_row: FlowRect,
    /// The band and the side row together, full width: what a header click owns.
    pub header: FlowRect,
    pub chart: FlowRect,
}

#[must_use]
pub fn flow_pane_layout(left: f32, top: f32, right: f32, bottom: f32) -> FlowPaneLayout {
    flow_pane_layout_scaled(left, top, right, bottom, 1.0)
}

/// Text-dependent heights shared by painting and pointer admission.
pub fn flow_pane_layout_scaled(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    scale: f32,
) -> FlowPaneLayout {
    let scale = scale.max(1.0);
    let band_bottom = (top + BAND_HEIGHT_PX * scale).min(bottom);
    let row_bottom = (band_bottom + SIDE_HEADER_HEIGHT_PX * scale).min(bottom);
    let inner_left = (left + FRAME_PX).min(right);
    let inner_right = (right - FRAME_PX).max(inner_left);
    FlowPaneLayout {
        band: FlowRect {
            left,
            top,
            right,
            bottom: band_bottom,
        },
        side_row: FlowRect {
            left: inner_left,
            top: band_bottom,
            right: inner_right,
            bottom: row_bottom,
        },
        header: FlowRect {
            left,
            top,
            right,
            bottom: row_bottom,
        },
        chart: FlowRect {
            left: inner_left,
            top: row_bottom,
            right: inner_right,
            bottom: (bottom - FRAME_PX).max(row_bottom),
        },
    }
}

/// The sides on screen for this view over a chart spanning `left..right`, with the
/// tape's divider if there is one, leftmost first: the one split every flow surface
/// reads. A hidden side has none; a closed side's rail stays outside the open one;
/// a pane without a tape (`shown` absent) is all candles. A divider on or past an
/// edge splits nothing.
#[must_use]
pub fn flow_sides(
    shown: Option<LaneView>,
    left: f32,
    right: f32,
    divider: Option<f32>,
) -> [Option<(CapsuleSide, f32, f32)>; 2] {
    let candles = |end| Some((CapsuleSide::Candles, left, end));
    let tape = |start| Some((CapsuleSide::Tape, start, right));
    match (shown, divider.filter(|x| *x > left && *x < right)) {
        (Some(LaneView::Beside), Some(x)) => [candles(x), tape(x)],
        (Some(LaneView::CandlesOnly), Some(x)) => [candles(x), None],
        (Some(LaneView::TapeOnly), x) => [tape(x.unwrap_or(left)), None],
        _ => [candles(right), None],
    }
}

/// The headers of a row spanning `left..right`: [`flow_sides`], a lone side's
/// header taking the whole row, the closed side's rail included.
#[must_use]
pub fn side_headers(
    shown: Option<LaneView>,
    left: f32,
    right: f32,
    split: Option<f32>,
) -> [Option<(CapsuleSide, f32, f32)>; 2] {
    match flow_sides(shown, left, right, split) {
        [Some((side, ..)), None] => [Some((side, left, right)), None],
        sides => sides,
    }
}

/// The candles' least width beside the strip, the floor the plot split keeps:
/// on a narrow trail the strip narrows, then goes, before the candles do.
pub const TRAIL_CANDLES_MIN_PX: f32 = 20.0;

/// The live strip's column on the trail, `width` wide against the tape's divider,
/// leaving [`TRAIL_CANDLES_MIN_PX`] of candles right of the chart's `left`: its left
/// and right edges. Only beside the tape; elsewhere see [`gutter_strip_px`].
#[must_use]
pub fn trail_strip(
    shown: Option<LaneView>,
    left: f32,
    divider: Option<f32>,
    width: f32,
) -> Option<(f32, f32)> {
    let divider = divider.filter(|_| shown == Some(LaneView::Beside) && width > 0.0)?;
    let strip_left = (divider - width).max(left + TRAIL_CANDLES_MIN_PX);
    (strip_left < divider).then_some((strip_left, divider))
}

/// The strip width the plot carves before the price gutter: the strip's own
/// unless the trail takes it beside the tape. The tape alone has no strip.
#[must_use]
pub fn gutter_strip_px(shown: Option<LaneView>, width: f32) -> f32 {
    match shown {
        Some(LaneView::Beside | LaneView::TapeOnly) => 0.0,
        _ => width,
    }
}

/// What one side header carries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SideParts {
    pub plate: bool,
    /// The pane's bars control and its indicators button.
    pub bars: bool,
    pub window: bool,
    pub capsule: bool,
    pub pad_left: f32,
}

/// What the header for `side` carries, `first` in its row, on a pane with a tape
/// or without. The trail's carries the pane's bars and indicators, so a tape alone
/// has neither; the tape's carries the window; a pane without a tape names no side
/// and docks no capsule. The second starts further in, clear of the divider.
#[must_use]
pub fn side_parts(side: CapsuleSide, first: bool, has_tape: bool) -> SideParts {
    SideParts {
        plate: has_tape,
        bars: side == CapsuleSide::Candles,
        window: has_tape && side == CapsuleSide::Tape,
        capsule: has_tape,
        pad_left: if first {
            SIDE_PAD_LEFT_PX
        } else {
            SECOND_SIDE_PAD_LEFT_PX
        },
    }
}

/// Whether a flow pane's header row carries the pane's bars and indicators in this
/// view: the [`side_parts`] of the headers the row paints, asked by the scene too,
/// so the two never list what the other does not show.
#[must_use]
pub fn row_carries_bars(shown: Option<LaneView>) -> bool {
    let headers = side_headers(shown, 0.0, 2.0, Some(1.0))
        .into_iter()
        .flatten();
    let mut parts = headers
        .enumerate()
        .map(|(index, (side, ..))| side_parts(side, index == 0, shown.is_some()));
    parts.any(|parts| parts.bars)
}

/// The word on a side's plate.
#[must_use]
pub fn plate_word(side: CapsuleSide) -> &'static str {
    match side {
        CapsuleSide::Candles => "TRAIL",
        CapsuleSide::Tape => "TAPE",
        CapsuleSide::Time => "",
    }
}

/// How far the bars text clips before the capsule gives up its room.
pub const BARS_MIN_PX: f32 = 36.0;

/// The widths of a side header's items, left to right. An absent item is zero.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SideWidths {
    pub side: f32,
    pub pad_left: f32,
    pub plate: f32,
    pub bars: f32,
    pub indicators_with_words: f32,
    pub indicators_icon: f32,
    pub window: f32,
    pub capsule: f32,
}

/// What a side header keeps at a given width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideFit {
    pub plate: bool,
    pub indicators_words: bool,
    pub window: bool,
    pub capsule: bool,
}

/// The narrow rule of a side header, in the order things go. The trail's: the
/// word beside the indicators icon, then the plate, then the bars text clips down
/// to [`BARS_MIN_PX`], then the capsule; the icon and the clipped bars never go.
/// The tape's: the plate, then the window selector, then the capsule.
#[must_use]
pub fn side_fit(widths: &SideWidths) -> SideFit {
    let fits = |items: &[f32]| {
        let items: f32 = items.iter().map(|px| item_px(*px, SIDE_GAP_PX)).sum();
        let pads = widths.pad_left + SIDE_PAD_RIGHT_PX;
        pads + (items - SIDE_GAP_PX).max(0.0) <= widths.side
    };
    let SideWidths {
        plate,
        bars,
        window,
        capsule,
        ..
    } = *widths;
    let icon = widths.indicators_icon;
    SideFit {
        indicators_words: fits(&[plate, bars, widths.indicators_with_words, capsule]),
        plate: fits(&[plate, bars, icon, window, capsule]),
        window: fits(&[window, capsule]),
        capsule: capsule > 0.0 && fits(&[bars.min(BARS_MIN_PX), icon, capsule]),
    }
}

/// A docked capsule's corner in a header ending at `side_right`, spanning
/// `top..bottom`: against the header's far end, centred above its 1 px rule.
/// `None` when a short pane clamped the header below the capsule's height: the
/// capsule goes rather than rise over the band above or sink into the chart.
#[must_use]
pub fn docked_capsule_corner(
    side_right: f32,
    top: f32,
    bottom: f32,
    capsule_px: f32,
) -> Option<(f32, f32)> {
    let spare = bottom - top - 1.0 - DOCKED_CAPSULE_HEIGHT_PX;
    (spare >= 0.0).then_some((
        side_right - SIDE_PAD_RIGHT_PX - capsule_px,
        top + spare / 2.0,
    ))
}

/// What a header keeps free at its right end for `side`'s capsule with every
/// layer in it, the gap before it included.
#[must_use]
pub fn docked_reserve_px(side: CapsuleSide) -> f32 {
    let every = |toggle| LayerGlyph {
        toggle,
        on: true,
        blocked: None,
    };
    Capsule::of(side, every, Some(1.0)).width_px() + SIDE_GAP_PX
}

/// Where a docked capsule's first slot starts, from the capsule's own corner.
#[must_use]
pub fn docked_slot_origin(corner: (f32, f32)) -> (f32, f32) {
    (corner.0 + CAPSULE_FRAME_X_PX, corner.1 + 1.0)
}

/// The top of each of the grip's dots on a divider spanning `top..bottom`.
#[must_use]
pub fn grip_dots(top: f32, bottom: f32) -> [f32; 3] {
    let middle = f32::midpoint(top, bottom) - GRIP_DOT_PX / 2.0;
    [middle - GRIP_PITCH_PX, middle, middle + GRIP_PITCH_PX]
}

/// One line of the window selector's list.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowOption {
    pub label: String,
    pub selected: bool,
    /// What a click asks for ([`lane_window_pick`]): nothing on `auto` while it is
    /// in force and filed, so its zoom is kept; a fixed window in force is filed again.
    pub pick: Option<LaneWindow>,
}

/// What the selector reads this frame.
#[must_use]
pub fn window_label(state: &FlowHeaderState) -> String {
    lane_window_label(state.window, state.window_reference_ms)
}

/// The selector's list: the one the tape's menu offers, the window in force
/// marked. A stored window no preset names is in force with no line marked.
#[must_use]
pub fn window_options(state: &FlowHeaderState) -> Vec<WindowOption> {
    lane_window_options()
        .into_iter()
        .map(|window| WindowOption {
            label: lane_window_label(window, state.window_reference_ms),
            selected: same_lane_window(state.window, window),
            pick: lane_window_pick(state.window, state.window_setting, window),
        })
        .collect()
}

#[cfg(test)]
#[path = "flow_band_tests.rs"]
mod flow_band_tests;
