//! Series revision and deferred drawing-anchor bookkeeping owned by a pane.
mod install_effects;

/// A pane-side effect of installing a classified history prefix change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixInstallEffect {
    ShiftViewport(isize),
    ShiftDrawings(isize),
    ShiftIndicatorRows(usize),
    RebuildIndicators,
}

#[derive(Debug, Default)]
pub struct HistoryState {
    revision: u64,
    pending_reanchor: Option<usize>,
}
impl HistoryState {
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn changed(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }
    /// Repeated resets retain the first series' anchor basis.
    pub fn defer_reanchor(&mut self, old_slots: usize) {
        self.pending_reanchor.get_or_insert(old_slots);
    }
    #[must_use]
    pub fn settle_reanchor(&mut self, slots: usize) -> Option<usize> {
        if slots == 0 {
            None
        } else {
            self.pending_reanchor.take()
        }
    }
    #[must_use]
    pub fn edge_anchor(viewport: &crate::viewport::Viewport, slots: usize) -> (usize, f32) {
        let edge = viewport.right_edge_bar(slots);
        let reference = (edge.floor().max(0.0) as usize).min(slots.saturating_sub(1));
        (reference, edge - reference as f32)
    }
}

/// Deterministic folds are identified by their length and endpoint windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefixIdentity {
    pub count: usize,
    pub first: Option<i64>,
    pub last: Option<i64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixChange {
    Unchanged,
    LeadOnly,
    Replace { delta: isize },
}
impl HistoryState {
    pub fn prefix_change(
        &mut self,
        old: PrefixIdentity,
        new: PrefixIdentity,
        lead_changed: bool,
    ) -> PrefixChange {
        if old == new {
            if lead_changed {
                self.changed();
                PrefixChange::LeadOnly
            } else {
                PrefixChange::Unchanged
            }
        } else {
            self.changed();
            PrefixChange::Replace {
                delta: new.count as isize - old.count as isize,
            }
        }
    }
}

#[cfg(test)]
#[path = "pane_history_tests.rs"]
mod pane_history_tests;
