//! Running the armed strategy instances against the bars that just closed.
//!
//! The bridge between a print landing and a paper account hearing about it:
//! the tab's [`TabStrategies`] judges, and this lends it what only the panes
//! know — which drawings still exist, the region each marks, the bar still
//! forming. Deliberately cheap when nothing is armed — the common case, and
//! the one a per-trade path must not start charging for.
use std::borrow::BorrowMut;

use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::state::dec_from_f64;
use quantick_drawings::{DrawingId, DrawingTool, Drawings};
use quantick_paper::PaperAccount;
use quantick_session::pane_core::{PaneCore, PaneFlow};
use quantick_session::paper::TabPaper;
use quantick_session::strategies::{Print, TabStrategies};
use quantick_strategy::sound::Cue;
use quantick_workspace::canvas::presets::MAX_CANVAS_PANES;
use smallvec::SmallVec;

/// Resolve the drawing an instance is anchored to into the kernel's
/// terms, for the bar that closed at `slot`: the price band between the
/// rectangle's anchors, and whether that slot falls inside its span of
/// the tape. `None` when the drawing is gone, marks another market, or
/// lost its footing on this series — a region that cannot honestly be
/// tested holds fire.
///
/// The one name both the closed-bar and the forming-bar paths resolve by.
#[must_use]
pub fn drawing_region(
    drawings: &Drawings<DrawingTool>,
    id: DrawingId,
    slot: usize,
) -> Option<(quantick_strategy::Region, bool)> {
    let (a, b, active) = quantick_drawings::alert_geometry::region_at(drawings, id, slot)?;
    Some((
        quantick_strategy::Region::new(dec_from_f64(a)?, dec_from_f64(b)?),
        active,
    ))
}

/// Evaluate `panes` against the print the paper account has already consumed.
/// The flow pane comes first, then the context stack: a strategy armed on the
/// second stacked chart has to trade and ring like one armed on the first.
/// The supplied clock only governs alarms; commands still acknowledge immediately.
pub fn evaluate<'p, A, T, F>(
    paper: &mut TabPaper<A>,
    strategies: &mut TabStrategies<DrawingId>,
    panes: impl IntoIterator<Item = &'p PaneCore<T, F>>,
    now_ms: u64,
) -> Vec<Cue>
where
    A: BorrowMut<PaperAccount>,
    T: WorkerThreads + 'p,
    F: PaneFlow + 'p,
{
    let events = paper.account_mut().borrow_mut().drain_bot_events();
    let panes: SmallVec<[&PaneCore<T, F>; MAX_CANVAS_PANES]> = panes.into_iter().collect();
    let ids: SmallVec<[u64; MAX_CANVAS_PANES]> = panes.iter().map(|pane| pane.id).collect();
    let pane = |id: u64| panes.iter().copied().find(|pane| pane.id == id);
    let answer = strategies.evaluate(
        &ids,
        paper,
        Print {
            events: &events,
            now_ms,
        },
        |id, drawing| pane(id).is_some_and(|pane| pane.drawings.index_of(drawing).is_some()),
        |id, drawing, slot| pane(id).and_then(|pane| drawing_region(&pane.drawings, drawing, slot)),
        |id| pane(id)?.series.forming(),
    );
    (paper.account_mut().borrow_mut()).set_bot_listening(answer.watching > 0);
    answer.alarms
}

/// What the bot riding `drawing` is doing, in the sentence its badge reads:
/// the instance's own text, then the one clause that decided. The region's
/// own state wins over the kernel's reason (a paused band would otherwise
/// read "region not active", true of the span and a lie about the band);
/// then an armed region the tape has run past; then a gate that refused
/// this bar, alone; else the ruler's reading of this bar, with an older
/// refusal behind it marked as past.
#[must_use]
pub fn badge_text<T>(
    instance: &quantick_strategy::anchors::AnchoredInstance<DrawingId>,
    riders: usize,
    drawing: &quantick_drawings::Drawing<T>,
    all_hidden: bool,
    closed_slots: usize,
) -> String {
    use quantick_drawings::alert_geometry::{region_can_fire, region_pause};
    let mut text = quantick_strategy::anchors::badge_text(instance, riders);
    let armed = matches!(instance.armed.state(), quantick_strategy::ArmedState::Armed);
    if let Some(pause) = region_pause(drawing, all_hidden) {
        text.push_str(" · ");
        text.push_str(pause);
        return text;
    }
    if armed && !region_can_fire(drawing, closed_slots) {
        text.push_str(" · region ended — stretch it right");
        return text;
    }
    let held = instance.armed.hold_reason();
    if let Some(held) = held.filter(|held| held.fresh) {
        text.push_str(" · ");
        text.push_str(held.reason);
        return text;
    }
    if armed {
        text.push_str(" · ");
        text.push_str(&instance.armed.trigger().status());
    }
    if let Some(held) = held {
        text.push_str(" · last held: ");
        text.push_str(held.reason);
    }
    text
}

#[cfg(test)]
#[path = "pane_strategies_tests.rs"]
pub(crate) mod tests;
