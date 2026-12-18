//! Which pane Ctrl+Z and Ctrl+Y step. The window the trader works in comes
//! first: its pane's history is stepped until empty, and only then the
//! newest step held by any other pane or window, on the counter
//! `quantick_drawings::Drawings::last_undo_seq` reads.
use super::Tab;
use crate::tab_shell::TabShell;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::{DrawingIntent, DrawingTool, Drawings};
use quantick_workspace::arrangement::Arrangement;

/// The top of the stack `intent` pops; `None` for any other intent.
fn top(drawings: &Drawings<DrawingTool>, intent: &DrawingIntent) -> Option<u64> {
    match intent {
        DrawingIntent::Undo => drawings.last_undo_seq(),
        DrawingIntent::Redo => drawings.last_redo_seq(),
        _ => None,
    }
}

/// The `(tab id, side)` an Undo or Redo `intent` steps: `current` while its
/// pane has a step, else the pane, on any tab, holding the newest one.
/// `None` when no pane has one (or `intent` is neither).
pub fn history_target<'a, S: TabShell + 'a>(
    tabs: impl IntoIterator<Item = (u64, &'a Tab<S>)>,
    current: (u64, PaneSide),
    intent: &DrawingIntent,
) -> Option<(u64, PaneSide)> {
    let mut newest: Option<(u64, (u64, PaneSide))> = None;
    for (id, tab) in tabs {
        for side in tab.sides() {
            let Some(seq) = top(&tab.pane(side).drawings, intent) else {
                continue;
            };
            if (id, side) == current {
                return Some(current);
            }
            if newest.is_none_or(|(held, _)| seq > held) {
                newest = Some((seq, (id, side)));
            }
        }
    }
    newest.map(|(_, target)| target)
}

impl<S: TabShell> Tab<S> {
    /// Fold an Undo or Redo `intent` into `side`'s marks and let go of what
    /// rode a mark it took away.
    pub fn step_drawing_history(&mut self, side: PaneSide, intent: DrawingIntent) {
        let effects = quantick_drawings::update(&mut self.pane_mut(side).drawings, intent);
        if quantick_drawings::DrawingEffect::any_strand_riders(&effects) {
            self.sweep_strategy_orphans(side);
        }
    }
}

/// Step `intent` on [`history_target`] from the active tab's drawing pane;
/// answers the `(tab id, side)` stepped. The active tab never changes.
pub fn step_drawing_history<S: TabShell>(
    tabs: &mut Arrangement<Tab<S>>,
    intent: DrawingIntent,
) -> Option<(u64, PaneSide)> {
    let current = (tabs.active_id(), tabs[tabs.active_index()].drawing_side());
    let target = history_target(tabs.iter_with_ids(), current, &intent)?;
    tabs.by_id_mut(target.0)?
        .step_drawing_history(target.1, intent);
    Some(target)
}
