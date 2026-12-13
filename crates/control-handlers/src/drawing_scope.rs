//! `annotate.drawing_scope.set`: where one drawing shows, decided here so the
//! call, the context bar and the inspector agree. The app only finds the pane
//! and journals.

use crate::call::{answer, parse};
pub use crate::wire::drawing_scope::*;
use quantick_control::error::ControlError;
use quantick_control::wire::WireU64;
use quantick_drawings::{DrawingId, DrawingScope, DrawingTool, Drawings};
use serde_json::Value;

use quantick_operability::{Mapping, Source, UiBehaviour};

/// The doors into this family's calls, joined into the UI behaviour matrix by
/// its manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "drawing.scope.toggle",
    title: "Show one drawing on every timeframe of its layout, or keep it to its chart; \
                and on every layout of its market",
    reach: "the object context bar's sharing button, beside Hide, and the inspector's \
                Show on all timeframes and All windows checkboxes",
    keys: &[(
        Source::Authored,
        "the context bar's sharing button and the inspector checkboxes are widgets, not \
             registry entries",
    )],
    mapping: Mapping::Capabilities(&["annotate.drawing_scope.set"]),
}];

#[cfg(test)]
#[path = "drawing_scope_tests.rs"]
mod drawing_scope_tests;

/// Set the scope `input` names on the drawing it names in `drawings`, the
/// store of a pane cut at `bars`, as one undo step; a drawing already
/// standing there is left untouched. The next write of the pane stores it:
/// a drawing kept to its chart is pinned to `bars` then.
///
/// `all_windows`, when named, is set in the same undo step, by the store's
/// one rule for a pick ([`Drawings::pick_where_shown`]).
///
/// # Errors
/// An id the store does not show, `all_charts` for a drawing with an anchor
/// that names no market instant, and `all_windows: true` beside
/// `this_chart`.
pub fn set_scope(
    drawings: &mut Drawings<DrawingTool>,
    input: &DrawingScopeInput,
    bars: &str,
) -> Result<DrawingScopeResult, ControlError> {
    let index = drawings
        .shown_index_of(DrawingId(input.drawing_id.get()))
        .ok_or_else(|| input.unknown_drawing())?;
    let drawing = &drawings.items()[index];
    if input.scope == ScopeName::AllCharts && !drawing.shareable() {
        return Err(no_market_time(drawing.tool.id()));
    }
    if input.scope == ScopeName::ThisChart && input.all_windows == Some(true) {
        return Err(all_windows_needs_all_charts(drawing.tool.id()));
    }
    let scope = match input.scope {
        ScopeName::AllCharts => DrawingScope::AllCharts,
        ScopeName::ThisChart => DrawingScope::ThisChart,
    };
    // The pick, not what shows: an undated copy of a mark on every timeframe
    // shows on its chart alone until dated, and a call keeping it there holds.
    let changed = drawings.pick_where_shown(index, scope, input.all_windows);
    let after = &drawings.items()[index];
    let pinned = !after.all_timeframes() && !after.legacy_unpinned;
    let readback = ScopeReadback {
        pinned_bars: pinned.then(|| bars.to_owned()),
        all_windows: drawings.in_all_windows(index),
        layout_id: after.layout.map(|layout| layout.0),
    };
    Ok(input.result(readback, changed))
}

/// The whole call: `pane` finds the named pane's store and the bars it is cut
/// to, `journal` records the result under its event kind.
///
/// # Errors
/// Malformed input, a pane `pane` refuses, and what [`set_scope`] refuses.
pub fn call<'a, J>(
    input: &Value,
    pane: impl FnOnce(WireU64, WireU64) -> Result<(&'a mut Drawings<DrawingTool>, String), ControlError>,
    journal: impl FnOnce(&'static str, Value) -> J,
) -> Result<Value, ControlError> {
    let input: DrawingScopeInput = parse(input)?;
    let (drawings, bars) = pane(input.tab_id, input.pane_id)?;
    let result = set_scope(drawings, &input, &bars)?;
    let _ = journal(DRAWING_SCOPE_EVENT_KIND, event_payload(&result));
    answer(&result)
}
