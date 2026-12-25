//! Wire snapshots for semantic pointer state and current UI selections.

use quantick_control::annotation::PaneSideDto;
use quantick_control::wire::AvailabilitySnapshot;
use quantick_control::wire::{CanonicalDecimal, WireU64};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::chart::BarSnapshot;
use quantick_control::wire::{canonical_decimal, wire_usize};
use quantick_orderflow::FlowCellHit;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CursorSnapshot {
    pub active_tab_id: WireU64,
    pub focused_pane_id: WireU64,
    pub focused_pane_side: PaneSideDto,
    pub pointer: Option<PointerSnapshot>,
    pub pointer_availability: AvailabilitySnapshot,
    pub semantic_scene: AvailabilitySnapshot,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
///
/// `screen_x_px` and `screen_y_px` keep their names for the clients already
/// reading them, but the unit is the window's **logical points** — what the
/// window lays out in, and what `scene.controls` reports a control's rectangle
/// in, so a pointer and a rectangle can be compared without a scale factor
/// neither side knows. On a 200% display the framebuffer holds twice these
/// numbers.
pub struct PointerSnapshot {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    pub pane_side: PaneSideDto,
    pub pane_focused: bool,
    pub feed_id: String,
    pub symbol: String,
    #[schemars(extend("x-unit" = "logical_points"))]
    pub screen_x_px: CanonicalDecimal,
    #[schemars(extend("x-unit" = "logical_points"))]
    pub screen_y_px: CanonicalDecimal,
    pub band: String,
    pub axis_value: Option<CanonicalDecimal>,
    pub axis_unit: String,
    pub price: Option<CanonicalDecimal>,
    pub slot: Option<WireU64>,
    pub bar: Option<BarSnapshot>,
    pub flow_cell: Option<FlowCellSnapshot>,
    pub drawing: Option<DrawingHitSnapshot>,
    pub control_id: Option<String>,
    pub control_id_availability: AvailabilitySnapshot,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FlowCellSnapshot {
    pub generation: WireU64,
    pub side: String,
    pub price_bucket: CanonicalDecimal,
    pub price_span: CanonicalDecimal,
    pub quantity: CanonicalDecimal,
    /// The closed-bar slots under the cell. A cell that lies wholly in the
    /// live lane or on a held tape has none: both bounds then equal the lane
    /// boundary, and `live_lane` or `held_tape_end_unix_ms` says where it is.
    pub start_slot: WireU64,
    pub end_slot_exclusive: WireU64,
    /// The cell is today's book in the live lane; false on a held tape.
    pub live_lane: bool,
    /// Where the tape is held when the cell is the recorded book beside a
    /// tape panned into the past; absent for every other cell. Optional on
    /// the wire so v1 readers remain compatible with snapshots produced
    /// before a tape could be held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_tape_end_unix_ms: Option<i64>,
    /// The live book carried past its last confirmation to the lane's live
    /// edge: the book as last confirmed, not depth observed there. Omitted
    /// when false, so v1 readers remain compatible.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carried: bool,
    /// Quantity is a duration-weighted mean, rather than instantaneous depth.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub time_averaged: bool,
    /// Current book snapshot in chart forward space; no historical time claim.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub current_book_preview: bool,
    /// Update ID of the exact current book used to build this painted frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_book_update_id: Option<WireU64>,
    /// Book timeline timestamp, preserved with cached frames: source event time
    /// for updates, effective coverage start for snapshots (not local arrival).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub source_book_unix_ms: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DrawingHitSnapshot {
    pub owner_pane_id: WireU64,
    pub owner_pane_side: PaneSideDto,
    pub mirrored: bool,
    pub drawing_id: WireU64,
    pub tool_id: String,
    pub label: String,
    pub user_label_present: bool,
    pub handle_index: Option<WireU64>,
    pub selected: bool,
    pub locked: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SelectionSnapshot {
    pub active_tab_id: WireU64,
    pub focused_pane_id: WireU64,
    pub focused_pane_side: PaneSideDto,
    pub drawing: Option<DrawingSelectionSnapshot>,
    pub paper_trade_row: Option<PaperTradeSelectionSnapshot>,
    /// The journaled trade picked in the trades list, which the chart marks
    /// whatever its "Show trades" choice says; absent while none is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journaled_trade: Option<JournaledTradeSelectionSnapshot>,
    pub event_row: AvailabilitySnapshot,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DrawingSelectionSnapshot {
    pub pane_id: WireU64,
    pub pane_side: PaneSideDto,
    pub drawing_id: WireU64,
    pub tool_id: String,
    pub label: String,
    pub user_label_present: bool,
    pub band: String,
    /// The same band in the shape an `annotate.*.create` call takes as
    /// `band`, so a listed mark's band can be handed straight back; absent for
    /// a time-only mark, which has no value axis. Optional in the schema only
    /// so v1 readers stay compatible.
    #[serde(default)]
    pub annotation_band: Option<quantick_control::annotation::AnnotationBand>,
    pub scope: String,
    pub locked: bool,
    pub hidden: bool,
    pub foreign_market: bool,
    pub off_series: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaperTradeSelectionSnapshot {
    pub row_index: WireU64,
    pub provenance: String,
}

/// A journaled trade picked in the trades list, named as `journal.sessions`
/// names one: its session file and which of that file's trades it is.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JournaledTradeSelectionSnapshot {
    pub session: String,
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub opened_unix_ms: i64,
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub closed_unix_ms: i64,
    /// How many earlier trades of the session share both times.
    pub nth: u32,
}

pub fn flow_cell_snapshot(cell: FlowCellHit) -> FlowCellSnapshot {
    FlowCellSnapshot {
        generation: WireU64::new(cell.generation),
        side: cell.side.to_string(),
        price_bucket: canonical_decimal(cell.price_bucket),
        price_span: canonical_decimal(cell.price_span),
        quantity: canonical_decimal(cell.quantity),
        start_slot: wire_usize(cell.start_slot),
        end_slot_exclusive: wire_usize(cell.end_slot_exclusive),
        live_lane: cell.live_lane,
        held_tape_end_unix_ms: cell.held_tape_end_ms,
        carried: cell.carried,
        time_averaged: cell.time_averaged,
        current_book_preview: cell.current_book_preview,
        source_book_update_id: cell
            .current_book_source
            .and_then(|source| source.update_id)
            .map(WireU64::new),
        source_book_unix_ms: cell.current_book_source.map(|source| source.event_ms),
    }
}
