//! A drawing gesture in flight: everything a press has resolved but a release
//! has not yet finished with. A press resolves what it landed on once; the
//! frames until the release must not ask again. Pointer updates live in
//! `pointer`, placement in `placing`; the marks themselves and the plain hover
//! position are not here. Plain data in screen pixels ([`Px`]): the window
//! reads its pointer into a [`PointerFrame`] or a [`PlacementFrame`].

mod band;
mod band_label;
mod band_scenes;
mod placing;
mod pointer;
mod projection;
mod shared;

#[cfg(test)]
mod marks_tests;
#[cfg(test)]
mod painted_bounds_tests;

pub use band::{
    ABSENT_BAND_REFUSAL, Band, Bands, COLLAPSED_BAND_REFUSAL, MAX_BANDS, asked_band, band_at,
    band_of, band_refusal, drawing_in_band, magnet_value_of, pane_key,
};
pub use band_label::{BandLabel, label_for};
pub use band_scenes::{DraftScene, DrawPass, OffBandCaret};
pub use placing::{
    PlacementCompletion, PlacementDefaults, PlacementFrame, PlacementOptions, PlacementOutcome,
    placement_surface,
};
pub use pointer::{PointerFrame, PointerOutcome};
pub use projection::{
    ClickKind, DrawingProjection, PaneSeriesRead, PressTarget, magnet_price_of, snap_bar_to_tape,
};
pub use shared::{
    PaneIndex, SharedDrag, SharedEdit, SharedInteraction, SharedMarksMut, SharedPick,
    SharedPointer, SharedSource, selection_side,
};

#[cfg(any(feature = "drawing-harness", test))]
use crate::Constrain;
use crate::{ChartPoint, DrawingTool, Px, PxRect};

type Marks = crate::Drawings<DrawingTool>;
type Mark = crate::Drawing<DrawingTool>;

/// Hit radius for selecting a drawing anchor, in logical pixels.
pub const DRAWING_SELECT_RADIUS_PX: f32 = 10.0;

/// Hit radius for a selected drawing's editable anchor.
pub const DRAWING_ANCHOR_RADIUS_PX: f32 = 12.0;

/// How near the pointer must be to one of an indicator band's own values
/// for the magnet to take the anchor there.
pub const MAGNET_REACH_PX: f32 = 12.0;

/// How far past a candle's high or low (inside it always counts) the magnet
/// still takes the anchor onto its nearest OHLC: a hand's wobble, no more, so
/// a free diagonal through empty price stays drawable.
pub const CANDLE_MAGNET_REACH_PX: f32 = 24.0;

/// The candle magnet has no reach: [`crate::AnchorSnap::NearestOhlc`]
/// never lets go, however far the pointer floats from the candle.
pub const MAGNET_REACH_UNLIMITED_PX: f32 = f32::INFINITY;

/// Minimum pointer travel that turns one press/release into drag placement.
pub const DRAWING_DRAG_THRESHOLD_PX: f32 = 4.0;

/// How far a press must travel before its release finishes an object as a
/// drag-out instead of a click. Larger than [`DRAWING_DRAG_THRESHOLD_PX`]
/// (whether a gesture is a drag at all), since 4 px is inside a click's
/// wander. A shorter release leaves the draft alive: click-move-click.
pub const DRAWING_DRAG_COMPLETES_PX: f32 = 12.0;

/// How far the pointer must travel before a freehand stroke records another
/// point: a circle keeps its shape, a scribble stores tens of anchors rather
/// than hundreds (each is paint and hit-test work every frame).
pub const FREEHAND_MIN_STEP_PX: f32 = 4.0;

/// Hard ceiling on one stroke's points, so its cost stays bounded.
pub const FREEHAND_MAX_POINTS: usize = 512;

/// A pointer and a modifier for a run with nobody at the keyboard; see
/// [`PaneGestures::parked_hand`].
#[cfg(any(feature = "drawing-harness", test))]
#[derive(Debug, Clone, Copy)]
pub struct ParkedHand {
    pub position: Px,
    pub constrain: Constrain,
}

/// What the pointer is currently doing to a drawing, if anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawingDrag {
    #[default]
    None,
    Translate,
    /// A grab on one of the object's handles. `handle` indexes the tool's own
    /// handle list, not necessarily the anchors: only the tool may turn it
    /// into new geometry.
    Handle {
        drawing_index: usize,
        handle: usize,
    },
    /// A move whose drawing lost the selection mid-drag: the chart must not
    /// pan, but the geometry stays put.
    Blocked,
}

impl DrawingDrag {
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// The cursor a gesture asks the window to show, by meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureCursor {
    Move,
    Resize,
    ResizeHorizontal,
    ResizeVertical,
    /// A band one click would run out to the chart edge. Never the side
    /// line's cursor: the two zones sit side by side.
    ExtendSide,
    /// Geometry that refuses: locked, or a band that cannot take an anchor.
    NotAllowed,
    Crosshair,
    /// The armed pencil under the hand, in the colour its next stroke takes.
    Pencil(quantick_appearance::PremultipliedRgba),
}

/// A body drag in flight: the drawing it grabbed, the pointer last frame, and
/// the anchors as the hand alone has moved them. Each frame adds only its own
/// travel under its own axes, so a rescale under a still hand moves nothing;
/// the magnet snaps a copy, so its correction never accumulates into `free`.
pub struct TranslateFrom {
    pub index: usize,
    pub last: Px,
    pub free: Vec<ChartPoint>,
}

impl PaneGestures {
    /// [`crate::Drawings::shift_bars`] for the one copy of anchors the store
    /// does not hold, so history landing under a body drag does not jump it.
    pub fn shift_bars(&mut self, delta: isize) {
        for point in self
            .translate_from
            .iter_mut()
            .flat_map(|from| &mut from.free)
        {
            point.bar += delta as f32;
        }
    }

    pub fn cancel_drag(&mut self) {
        self.drag = DrawingDrag::None;
        self.translate_from = None;
    }
}

/// One pane's marks beside the series they anchor to: the store, and the
/// gesture holding the one copy of anchors the store does not. A change of
/// bar space has to reach both, or an object jumps under the hand.
pub struct PaneMarksMut<'a> {
    pub drawings: &'a mut Marks,
    pub gestures: &'a mut PaneGestures,
    pub series: PaneSeriesRead<'a>,
}

impl PaneMarksMut<'_> {
    /// Re-express the marks against the series held now, `old_slots` being
    /// the length of the series they were anchored to. The one call behind
    /// every re-cut; marks are never dropped by a state change.
    pub fn reanchor(self, old_slots: usize) {
        let slots = (old_slots, self.series.slots());
        let dated_until = self.series.projected_dated_until();
        let slot_of = |time| self.series.slot_of_time(time);
        self.drawings
            .reanchor(slots.0, slots.1, dated_until, slot_of);
        // A body drag in flight holds its own copy of the anchors: same map.
        if let Some(from) = self.gestures.translate_from.as_mut() {
            crate::reanchor_points(&mut from.free, slots, dated_until, &slot_of);
        }
    }

    /// Move the marks with `delta` bars that arrived in front of them, then
    /// put any mark the longer series now reaches back on its own instant.
    pub fn shift_bars(self, delta: isize) {
        self.drawings.shift_bars(delta);
        self.gestures.shift_bars(delta);
        let dated_until = self.series.projected_dated_until();
        self.drawings
            .resettle_off_series(dated_until, |time| self.series.slot_of_time(time));
    }
}

/// Drawing placement and movement state. Anchors are chart coordinates; only
/// the current hover and press position are transient pixels.
#[derive(Default)]
pub struct PaneGestures {
    /// Where the next anchor would land, as the input pass resolved it.
    pub hover: Option<ChartPoint>,
    /// The object whose content the on-chart editor holds, set by the host
    /// each frame, so the object does not paint its words twice.
    pub content_editing: Option<usize>,
    /// The band the next anchor would land in; the draw pass puts the accent
    /// hairline on its top edge. `None` when no tool is armed.
    pub band_hint: Option<PxRect>,
    pub press_position: Option<Px>,
    pub press_started_empty: bool,
    /// The hand a run has when nobody is at the mouse: the
    /// `QUANTICK_DRAWING_DRAFT` harness hook, so a click-free launch reaches
    /// the half-placed preview. Read exactly where the real pointer and
    /// modifier are, so everything downstream runs the code a hand runs.
    #[cfg(any(feature = "drawing-harness", test))]
    pub parked_hand: Option<ParkedHand>,
    /// The last screen position a freehand stroke recorded, for decimation.
    pub freehand_last_position: Option<Px>,
    /// What the press resolved under the Pointer tool, held until its click
    /// completes; `Some(None)` is a press on empty canvas (deselect). Held
    /// because a selection opens the inspector and narrows the chart, so a
    /// re-hit-test on release would ask a different chart.
    pub press_pick: Option<Option<usize>>,
    /// Where a move/resize gesture pressed, while still under
    /// `DRAWING_DRAG_THRESHOLD_PX`, so a click's tremor moves nothing. `None`
    /// once passed: the object then follows the pointer.
    pub drag_pending_from: Option<Px>,
    /// The last release read as a click; a double click completes it only
    /// near its press, on its drawing.
    pub last_click: Option<pointer::LastClick>,
    pub drag: DrawingDrag,
    /// What a body drag grabbed; see [`TranslateFrom`].
    pub translate_from: Option<TranslateFrom>,
    /// A gesture this pane is running on a mark another pane holds.
    pub shared_drag: SharedDrag,
    /// The pane whose mark [`Self::shared_drag`] is moving.
    pub shared_drag_owner: Option<PaneIndex>,
    /// Where the shared press landed, while under the drag threshold.
    pub shared_drag_pending_from: Option<Px>,
    /// The market instant and price the pointer was last over: what a shared
    /// body drag sends its deltas against.
    pub shared_pointer_mark: Option<ChartPoint>,
    /// The held mark's own magnet, joining the rail's for this gesture.
    pub shared_drag_magnet: bool,
    /// The held mark's tool snap, which picks the magnet's candidates.
    pub shared_drag_snap: crate::AnchorSnap,
}
