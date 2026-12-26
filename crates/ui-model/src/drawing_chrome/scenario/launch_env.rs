//! The drawing chrome's opt-in launch hooks, read once at startup into a
//! [`Launch`] the host queues on the owner.
//!
//! Only `harness` builds (and tests) compile it, so a default build
//! reads none of these names. An unknown inspector tab is kept raw for the
//! host to report once the subscriber exists; every other malformed value
//! reads as unset.
use std::ffi::OsString;

use super::{DrawingDemoLaunch, DrawingDraft, DrawingsDemo, FrvpDemo, Launch};
use crate::drawing_chrome::InspectorTab;

/// What the drawing chrome's launch hooks asked for, as read.
#[derive(Debug, Default, PartialEq)]
pub struct DrawingChromeLaunch {
    pub launch: Launch,
    /// `QUANTICK_DRAWING_INSPECTOR_TAB` naming no tab, trimmed.
    pub rejected_tab: Option<String>,
}

impl DrawingChromeLaunch {
    /// Read every drawing-chrome hook through `lookup`: the process
    /// environment, or a test's. A value that is not Unicode is absent.
    pub fn capture(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        let mut read = |name| lookup(name).and_then(|value| value.into_string().ok());
        let manager = read("QUANTICK_DRAWINGS_MANAGER").is_some_and(|value| value == "1");
        let inspector = read("QUANTICK_DRAWING_INSPECTOR").is_some_and(|value| value == "1");
        let note = read("QUANTICK_TEXT_NOTE").is_some_and(|value| value == "1");
        let (tab, rejected_tab) = match read("QUANTICK_DRAWING_INSPECTOR_TAB") {
            None => (None, None),
            Some(value) => match value.trim() {
                "style" => (Some(InspectorTab::Style), None),
                "extra" => (Some(InspectorTab::Extra), None),
                "coordinates" => (Some(InspectorTab::Coordinates), None),
                other => (None, Some(other.to_owned())),
            },
        };
        let inspector_position =
            read("QUANTICK_DRAWING_INSPECTOR_POS").and_then(|value| parse_point(&value));
        let bar_position = read("QUANTICK_CONTEXT_BAR_POS").and_then(|value| parse_point(&value));
        Self {
            launch: Launch {
                demos: DrawingDemoLaunch::capture(lookup),
                manager,
                inspector,
                note,
                tab,
                inspector_position,
                bar_position,
            },
            rejected_tab,
        }
    }
}

impl DrawingDemoLaunch {
    /// Read the demo hooks; a scene's subordinate hooks are read only when
    /// the scene itself is asked for.
    pub fn capture(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        let mut read = |name| lookup(name).and_then(|value| value.into_string().ok());
        let gallery = read("QUANTICK_DRAWINGS_DEMO")
            .filter(|value| matches!(value.as_str(), "1" | "bands"))
            .map(|value| DrawingsDemo {
                bands: value == "bands",
                shared: read("QUANTICK_DRAWINGS_DEMO_SHARED")
                    .filter(|value| value == "0" || value == "1")
                    .map(|value| value == "1"),
                select_tool: read("QUANTICK_DRAWINGS_DEMO_SELECT"),
                only: read("QUANTICK_DRAWINGS_DEMO_ONLY")
                    .map(|ids| ids.split(',').map(|id| id.trim().to_owned()).collect()),
            });
        let recut = read("QUANTICK_DRAWINGS_DEMO_RECUT").is_some_and(|value| value == "1");
        let profile = read("QUANTICK_FRVP_DEMO")
            .filter(|value| matches!(value.trim(), "1" | "compare" | "stress"))
            .map(|value| FrvpDemo {
                compare: value.trim() == "compare",
                stress: value.trim() == "stress",
                select: read("QUANTICK_FRVP_DEMO_SELECT").is_some_and(|value| value.trim() == "1"),
            });
        let avwap = read("QUANTICK_AVWAP_DEMO").is_some_and(|value| value.trim() == "1");
        let draft = read("QUANTICK_DRAWING_DRAFT")
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|anchors| *anchors > 0)
            .map(|anchors| DrawingDraft {
                anchors,
                constrain: read("QUANTICK_DRAWING_CONSTRAIN").is_some_and(|value| value == "1"),
            });
        Self {
            gallery,
            recut,
            profile,
            avwap,
            draft,
        }
    }
}

/// Screen points: malformed or nonfinite input leaves automatic placement.
fn parse_point(raw: &str) -> Option<[f32; 2]> {
    let (x, y) = raw.split_once(',')?;
    let x: f32 = x.trim().parse().ok()?;
    let y: f32 = y.trim().parse().ok()?;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

quantick_operability::declare_hooks![
    /// `=1`: one anchored VWAP on the flow pane, anchored ~40 bars back with the 1σ and 2σ band
    /// pairs on — the band stack, its layered fills and the anchor marker in a single deterministic
    /// frame. The tool itself is registry-driven, so `QUANTICK_DRAWING_TOOL=anchored-vwap` arms it,
    /// `QUANTICK_DRAWINGS_DEMO=1` includes it, `QUANTICK_DRAWINGS_DEMO_SELECT=anchored-vwap`
    /// selects it (context bar + anchor handle), and `QUANTICK_DRAWING_INSPECTOR=1` opens the
    /// settings panel whose VWAP tab holds source and bands
    "QUANTICK_AVWAP_DEMO",
    /// `=1`: one of every registered drawing placed on the flow pane once it has bars, the last one
    /// selected so the inspector is on screen too. The pencil, which declares no anchor count of
    /// its own, gets a short freehand path.
    /// `=bands`: the same set, plus a level on each indicator pane's own value and a diagonal
    /// across it — the band projection under test. Pair with `QUANTICK_INDICATORS_AUTOSTART=1`
    "QUANTICK_DRAWINGS_DEMO",
    /// `=1`: re-cuts the bars under the demo objects after placing them, and adds one mark anchored
    /// before the loaded history — the two states a timeframe switch produces: every mark
    /// re-anchored onto the new bars, and one faded "off series"
    "QUANTICK_DRAWINGS_DEMO_RECUT",
    /// `=<tool id>`: selects that tool's demo object and centres the viewport on it. Selection is
    /// what puts an object's handles on screen, so this is the only way to photograph the grab
    /// points of a tool that is not last in the registry (`parallel-channel` for its corner and
    /// rail handles).
    /// It is also the hook that reaches the context bar, which is up for as long as something is
    /// selected — and it reaches a different bar per tool, which is the thing worth photographing,
    /// since the bar is built from the selected object's capabilities
    "QUANTICK_DRAWINGS_DEMO_SELECT",
    /// `=<tool ids>`: comma-separated tool ids: the gallery places only those, so one tool can be
    /// photographed without the other demo objects crowding it (`long-position,short-position`).
    /// Unknown ids place nothing; unset places every tool
    "QUANTICK_DRAWINGS_DEMO_ONLY",
    /// `=<1|0>`: demo objects show on all timeframes by default; `1` also splits the canvas so the
    /// other chart shows them, `0` keeps every demo object to its chart (the "Show only on this
    /// chart" state)
    "QUANTICK_DRAWINGS_DEMO_SHARED",
    /// `=1`: the parked hand of `QUANTICK_DRAWING_DRAFT` holds a **level**, as a held modifier
    /// would — so the draft's preview is the constrained one. Without it the draft is photographed
    /// free-hand, which is the other half of the same gesture and not the one a level-snap report
    /// is about
    "QUANTICK_DRAWING_CONSTRAIN",
    /// `=<anchors>`: the **half-placed** object: that many anchors of the tool armed by
    /// `QUANTICK_DRAWING_TOOL` already down, with the pointer parked where the next one would go. A
    /// draft's live preview is the whole feedback of a multi-anchor gesture, and it is the only
    /// surface that exists *between* two clicks — nothing else reaches it without a hand on the
    /// mouse. Clamped to one short of the tool's anchor count, so it always photographs a gesture
    /// in flight and never a finished object. `QUANTICK_DRAWING_TOOL=parallel-channel
    /// QUANTICK_DRAWING_DRAFT=2` is the channel mid-width, the state the "it draws a straight line"
    /// report was about
    "QUANTICK_DRAWING_DRAFT",
    /// `=1`: one fixed-range volume profile placed on the flow pane once it has bars. When the pane
    /// carries a venue history prefix the range straddles the seam, so the partial-coverage label
    /// ("profile from N of M bars") is on screen — the honesty surface this hook photographs.
    /// `=compare`: two adjacent profiles over the same stretch of liquidity map, one per
    /// over-heatmap mode (outline vs always-fill) — the silhouette decision's before/after in a
    /// single frame.
    /// `=stress`: stages 25 000 venue candles and a whole-time-pane profile in its bounded `loading
    /// N of M bars` state; pair with `QUANTICK_FRVP_FOLD_BUDGET=1` to hold it for capture
    "QUANTICK_FRVP_DEMO",
    /// `=1`: leaves the demo profile selected with its editing context bar visible
    "QUANTICK_FRVP_DEMO_SELECT",
    /// `=<x,y>`: the selected object's context bar **parked where a trader dragged it by the
    /// grip**, in screen points. The bar now keeps that position when the selection moves, so
    /// "parked" is a state that outlives one object and therefore one a capture has to be able to
    /// reach — and the grip drag that sets it is a gesture no scripted run has a hand for (the
    /// ParkedHand rule), exactly as with the popup's title bar. Pair with
    /// `QUANTICK_DRAWINGS_DEMO_SELECT=<tool id>`, which is what puts a bar on screen at all. Same
    /// *input* contract as `QUANTICK_DRAWING_INSPECTOR_POS`: off-screen coordinates are accepted on
    /// purpose (`3000,2000` photographs the host repairing the bar back into the pane the selection
    /// lives on, and clear of the live lane, which the parked path is held to exactly as the
    /// automatic one is), and text that is not a point is refused, so a typo shows automatic
    /// placement rather than an invented pixel. Not the same *lifetime*: the popup's parked point
    /// is a workspace field, this one is session state, so there is no `[chrome]` key to hand-write
    /// and no restore to photograph — a launch without the hook is the unparked bar. The way back
    /// is `ContextBar::clear_manual`, which the grip's double-click calls rather than reimplements
    /// — deliberately not Escape, a key a trader presses many times an hour to drop a selection
    "QUANTICK_CONTEXT_BAR_POS",
    /// `=1`: opens the object manager, which is where the "off series" and "other market" badges
    /// are read — and the only place a mark clamped off the visible window can be found at all
    "QUANTICK_DRAWINGS_MANAGER",
    /// `=1`: the full settings panel open at launch. Selecting a drawing no longer opens it — it
    /// raises the context bar, and the gear on that bar is the one door — so this is the only way
    /// to photograph the panel without a click. Pair with `QUANTICK_DRAWINGS_DEMO_SELECT`
    "QUANTICK_DRAWING_INSPECTOR",
    /// `=<x,y>`: the properties popup **parked where a trader dragged it**, in screen points,
    /// through the title-bar gesture's own function. That position is now remembered in the
    /// workspace and reused for every drawing selected afterwards, so it is a state a capture has
    /// to reach — and a drag is the only thing that sets one, which no scripted run has a hand for.
    /// Pair with `QUANTICK_DRAWING_INSPECTOR=1` and `QUANTICK_DRAWINGS_DEMO_SELECT=<tool id>`.
    /// Off-screen coordinates are accepted on purpose (`3000,2000` photographs the clamp repairing
    /// a position from a bigger monitor); text that is not a point is refused, so a typo shows
    /// automatic placement rather than an invented pixel. To photograph the *restore* instead of
    /// the drag, hand-write `inspector_position = [x, y]` into the `[chrome]` table of a scratch
    /// `QUANTICK_UI_STATE` file
    "QUANTICK_DRAWING_INSPECTOR_POS",
    /// `=<style|extra|coordinates>`: which tab the properties panel opens on. `extra` is the
    /// tool-owned one — a Fib's **Levels** editor, where the ratios, the per-level colours and the
    /// two default controls ("Save as default" / "Reset to factory") live. Pair with
    /// `QUANTICK_DRAWING_INSPECTOR=1` and `QUANTICK_DRAWINGS_DEMO_SELECT=fib-retracement`. An
    /// unknown value leaves the default tab rather than guessing
    "QUANTICK_DRAWING_INSPECTOR_TAB",
    /// `=1`: a note placed in the middle of the window with its **on-chart editor open** — the
    /// field where the words will be read, caret already in it, with the selection's context bar
    /// beside it. The editor exists only between a placement and the next click elsewhere, so no
    /// click-free launch could photograph it; the hook goes through the same two calls a click
    /// makes (`place_with` then `begin_inline_text_edit`), never a parallel path
    "QUANTICK_TEXT_NOTE"
];

#[cfg(test)]
#[path = "launch_env_tests.rs"]
mod tests;
