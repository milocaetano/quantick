//! The frame emitter's walk over the window's tabs: each open tab read as a
//! `quantick_control_handlers::semantic` tab. The frame hook that hands the
//! window to the baseline with the gateway's journal and clock is
//! `ControlAccess::emit_semantic_changes`; the window's own source, which
//! adds the selection only it can resolve, lends its tabs here.
//!
//! What a change *is* and how it is journaled lives in the handler crate;
//! this file only reads the tabs and panes into that vocabulary, allocating
//! nothing on a quiet frame.

use quantick_control::annotation::PaneSideDto;
use quantick_control_handlers::analysis::AnalysisPane;
use quantick_control_handlers::semantic::SemanticTab;
use quantick_control_handlers::tab_doors::pane_side_dto;
use quantick_session::{tab::Tab, tab_shell::TabShell};
use quantick_workspace::arrangement::Arrangement;

/// One open tab with its id, lent for the walk.
struct TabRead<'a, S: TabShell> {
    id: u64,
    tab: &'a Tab<S>,
}

impl<S: TabShell> SemanticTab for TabRead<'_, S>
where
    S::Pane: AnalysisPane,
{
    fn tab_id(&self) -> u64 {
        self.id
    }
    fn feed_id(&self) -> &str {
        &self.tab.core.active.0
    }
    fn symbol(&self) -> &str {
        &self.tab.core.active.1
    }
    fn connection(&self) -> &'static str {
        self.tab.link.feed_connection.word()
    }
    fn replay(&self) -> Option<(bool, bool)> {
        let replay = self.tab.link.replay.as_ref()?;
        Some((replay.status.playing, replay.status.finished))
    }
    /// [`Tab::panes`] and not a local `Vec`: walked on every frame, in the
    /// order both analysis scopes publish.
    fn visit_panes(&self, visit: &mut dyn FnMut(PaneSideDto, &dyn AnalysisPane)) {
        for (pane, side) in self.tab.panes() {
            visit(pane_side_dto(side), pane);
        }
    }
}

/// Visit every open tab, in order, as the semantic source walks them.
pub fn visit_tabs<S: TabShell>(tabs: &Arrangement<Tab<S>>, visit: &mut dyn FnMut(&dyn SemanticTab))
where
    S::Pane: AnalysisPane,
{
    for (id, tab) in tabs.iter_with_ids() {
        visit(&TabRead { id, tab });
    }
}
