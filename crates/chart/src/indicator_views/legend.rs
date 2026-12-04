//! The on-chart indicator legend's layout model: which rows survive a fold,
//! how tall the legend stands, what the folded puck's hover says, and the
//! actions a row can ask for. The app paints it with egui; every decision
//! about *what* it shows lives here, headless.
//!
//! What is said *once* by the legend and nowhere else never collapses at all
//! — see [`survives_collapse`], which is the invariant, not a promise.

use crate::geometry::compact_value;
use crate::indicator_session::SlotId;

use super::IndicatorView;

/// Gap between the pane's corner and the legend, in pixels.
pub const LEGEND_MARGIN_PX: f32 = 8.0;
/// Height of one row, in pixels: a small button plus egui's button padding,
/// which is the tallest widget in the row.
const ROW_HEIGHT_PX: f32 = 20.0;
/// Vertical gap between two rows, matching the spacing the frame sets.
pub const ROW_SPACING_PX: f32 = 3.0;
/// The frame's own vertical padding, top and bottom.
pub const FRAME_PADDING_Y_PX: f32 = 5.0;
/// How many folded indicators the puck names with their own colour dot before
/// it gives up and counts the rest.
///
/// Four fits the puck without turning it into the row it replaced. Past that
/// the dots stop being countable at a glance anyway, and the overflow reads
/// as `+N` — still never a bare integer, which beside the position HUD is a
/// number in the vocabulary of contracts.
pub const MAX_PUCK_DOTS: usize = 4;
/// How many folded indicators the puck's hover names before it says "+N more".
/// A tooltip taller than the chart it covers is not a way to read anything.
const MAX_HOVER_LINES: usize = 8;
/// How far this legend drops below the position HUD when both claim the
/// chart's top-left corner. See [`hud_offset_px`].
const HUD_OFFSET_PX: f32 = 64.0;

/// What the chevron's hover says on each half of the gesture.
///
/// The key is spelled the way `LEGEND_SHORTCUT` binds it — Ctrl+L. A tooltip
/// that names a key the app does not answer to is worse than one that names
/// none: the trader presses it, nothing happens, and the feature reads as
/// broken rather than as mis-documented.
pub const EXPAND_HINT: &str = "show every indicator (Ctrl+L)";
/// The expanded half of [`EXPAND_HINT`].
pub const COLLAPSE_HINT: &str = "collapse to a count — broken ones stay (Ctrl+L)";

/// What a legend row asked of the app this frame. The caller applies each
/// against the pane the legend was drawn for — never the focused pane, so a
/// row can never act on the chart beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegendAction {
    /// Flip the render-side eye (no recompute).
    ToggleHidden(SlotId),
    /// Open the settings dialog.
    OpenSettings(SlotId),
    /// Remove the indicator.
    Remove(SlotId),
    /// Fold the legend down to its count puck, or open it back up. Carries the
    /// state it wants rather than "toggle", so the hotkey, the harness hook
    /// and the chevron all name one outcome instead of three flips that can
    /// disagree about what they started from.
    SetCollapsed(bool),
}

/// How far down this legend starts when the position HUD claims the very
/// corner of *this* pane. Zero anywhere the HUD is not painting.
///
/// One owner for one number: the app places this legend with it, and the pane
/// stacks the order-flow key below the same corner with it. What it must be
/// asked is "does the HUD paint here", not "is there a position" — the HUD
/// rides the pane that owns order entry, which is the focused one. Ask the
/// wrong question and a split with a position open moves the overlap to the
/// other pane rather than removing it: chips that never dropped under a HUD
/// that is right on top of them, and 64 px reserved on the pane where no HUD
/// is.
#[must_use]
pub fn hud_offset_px(hud_paints_here: bool) -> f32 {
    if hud_paints_here { HUD_OFFSET_PX } else { 0.0 }
}

/// How much of the canvas's top-left corner this legend claims, measured
/// from the corner itself — its own margin included, zero when it draws
/// nothing.
///
/// Predicted rather than measured, so whoever stacks below it (the order-flow
/// key) lands correctly on the very first frame instead of printing over a
/// legend that had not been laid out yet. The app's
/// `the_predicted_stack_height_covers_what_the_legend_actually_draws` keeps
/// the prediction honest against the real layout.
#[must_use]
pub fn stack_height_px(views: &[IndicatorView], collapsed: bool) -> f32 {
    if views.is_empty() {
        return 0.0;
    }
    let rows = row_count(views, collapsed) as f32;
    LEGEND_MARGIN_PX
        + FRAME_PADDING_Y_PX * 2.0
        + rows * ROW_HEIGHT_PX
        + (rows - 1.0) * ROW_SPACING_PX
}

/// Whether a row keeps its place while the legend is collapsed.
///
/// The exception, and only the exception. A healthy row repeats what the
/// chart says elsewhere, so folding it costs the trader nothing. A row that
/// is errored or stale says something no other surface says — an indicator
/// disappearing with its message unread already cost the project once (B1).
///
/// It is written as a predicate over the view, not as a rule the drawing
/// remembers to apply, because both the painter and [`stack_height_px`] ask
/// it: there is no code path where the collapse holds power over a broken
/// indicator, which is a stronger statement than promising not to hide one.
#[must_use]
pub fn survives_collapse(view: &IndicatorView) -> bool {
    view.error.is_some() || view.stale.is_some()
}

/// How many rows the legend draws — the count puck included, since it is a
/// row of the same height as any other.
fn row_count(views: &[IndicatorView], collapsed: bool) -> usize {
    if !collapsed {
        return views.len();
    }
    1 + views.iter().filter(|view| survives_collapse(view)).count()
}

/// The rows the fold took off the chart, in the order they were added.
#[must_use]
pub fn folded_views(views: &[IndicatorView]) -> Vec<&IndicatorView> {
    views
        .iter()
        .filter(|view| !survives_collapse(view))
        .collect()
}

/// What the puck's hover says: one line per folded indicator, named and
/// valued, so "which ones?" is answered without opening anything.
///
/// A hidden row says so here, in the word its expanded row's silence means.
/// Without it the summary would report a name and no number and leave the
/// trader to guess whether the indicator is off, broken, or merely new.
#[must_use]
pub fn folded_summary(views: &[IndicatorView]) -> String {
    let folded = folded_views(views);
    let mut lines: Vec<String> = folded
        .iter()
        .take(MAX_HOVER_LINES)
        .map(|view| {
            let value = (!view.hidden).then(|| view.headline_value()).flatten();
            match value {
                Some(value) => format!("{}  {}", view.label(), compact_value(value)),
                // A hidden row has no value worth quoting — the same silence
                // its expanded row keeps, for the same reason.
                None => format!("{}  hidden", view.label()),
            }
        })
        .collect();
    if folded.len() > MAX_HOVER_LINES {
        lines.push(format!("+{} more", folded.len() - MAX_HOVER_LINES));
    }
    lines.join("\n")
}
