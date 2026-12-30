//! The canvas's fixed measures: the divider, the press area of a dragged-shut
//! pane's handle and the threshold that folds it. A leaf: every module of the
//! canvas reads these and this reads nothing, so no two modules lean on
//! each other for a number.

/// Width of the draggable divider between two panes, in pixels: a hairline
/// that ranks below the data either side; the hand grabs a wider band.
pub const CANVAS_DIVIDER_PX: f32 = 1.0;

/// How far past the line the grab of an upright split reaches where a closed
/// price axis ends at it: into the chart on the right, which has no price axis
/// and no order tags there. The strip on the left stays whole.
pub const CLOSED_AXIS_REACH_PX: f32 = 5.0;

/// How narrow a divider drag has to get before the pane is dismissed rather
/// than squeezed.
///
/// **In pixels, deliberately, and below [`MIN_PANE_WIDTH_PX`].** A share of
/// the canvas cannot be both: a fraction that sits under the floor on a
/// trading monitor sits over it on a laptop, and over it the floor never
/// binds — the pane would be dismissed while it still had room to be a chart,
/// and every width between the threshold and the floor would be unreachable.
///
/// Half the floor is the gesture: drag to the minimum and the pane holds
/// there; keep going, well past the point it stopped narrowing, and it is
/// dismissed. The travel past the floor is what makes the dismissal
/// deliberate.
pub const COLLAPSE_AT_PX: f32 = MIN_PANE_WIDTH_PX / 2.0;

/// How wide the press area of a folded pane's handle is.
///
/// A fold takes no width, so the pane it left would be a chart the canvas
/// silently dropped if nothing could be hit: the area reaches into the
/// neighbouring charts, where it costs nothing but the pointer's few pixels.
/// 24 px is the floor a pointer target is held to.
pub const COLLAPSED_HIT_PX: f32 = 24.0;

/// How far a hand pressed on a rail between two seams travels along the
/// split before its direction picks the seam it drags: past a hand's
/// jitter, short of any move a trader would feel as lost.
pub const PICK_SEAM_PX: f32 = 3.0;

/// Narrowest the column painter squeezes a pane to while it is still open.
///
/// A pane is not all chart. The price axis takes `plot_area`'s gutter constant (64 px)
/// off its right edge before a single candle is drawn, and the flow pane's
/// tape takes more. This was 120 px and the doc said "below this a chart stops
/// being one" — which was true of 120 px itself: a floored pane came out with
/// **22 px** of chart on a 1124 px canvas, the axis having claimed the rest.
/// The number has to leave a chart behind, not just a pane.
///
/// A trader who wants less than this wants the pane collapsed, which is a
/// different request with a different affordance — and, at half this width,
/// one the same drag reaches by carrying on.
pub const MIN_PANE_WIDTH_PX: f32 = 240.0;

/// The floor a pointer target is held to, checked where it cannot be missed.
///
/// A compile error rather than a failing test: this is a property of the
/// constant above, and a reader lowering it should be stopped by the build
/// rather than by a test run they might not reach.
const _: () = assert!(
    COLLAPSED_HIT_PX >= 24.0,
    "the collapsed rail's hit area is under the minimum size a pointer target is held to"
);
const _: () = assert!(
    COLLAPSE_AT_PX > 0.0,
    "a collapse threshold at zero can never be crossed, so the pane could never be dismissed"
);
const _: () = assert!(
    COLLAPSE_AT_PX < MIN_PANE_WIDTH_PX,
    "a collapse threshold at or above the pane's own floor makes the floor unreachable:      the pane would be dismissed while it still had room to be a chart"
);
