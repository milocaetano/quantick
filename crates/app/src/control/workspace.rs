//! The window's reads for `quantick_control_handlers::workspace`: its market
//! windows, clock, history settings, workspace book and layout strip; each
//! tab answers its own canvas and panes.

use quantick_control_handlers::workspace::{
    WorkspacePaneRead, WorkspaceScopePort, WorkspaceScopeTab, WorkspaceTabReading,
    WorkspaceWindowReading,
};

use crate::app::control_host::ControlPort;
use crate::pane::PaneSide;
use crate::tab::Tab;

impl WorkspaceScopePort for dyn ControlPort {
    fn workspace_window(&self) -> WorkspaceWindowReading<'_> {
        let health = self.health_reads();
        let (save_on_exit, performance_readings_visible, progressive_venue_history) =
            health.workspace_flags();
        let (history_reach, venue_lead_in) = health.history_settings();
        WorkspaceWindowReading {
            windows: self.market_windows(),
            timezone: self.chrome_reads().timezone(),
            save_on_exit,
            performance_readings_visible,
            progressive_venue_history,
            history_reach,
            sessions_span_minutes: health.history_reach_span_minutes(),
            venue_lead_in,
            replay_day_before: self.chrome_reads().replay_day_before(),
            book: self.workspace().book(),
            layouts: super::layout::layout_tabs(self),
        }
    }
    fn pane_layout_id(&self, tab_id: u64, index: usize) -> u64 {
        let layouts = self.workspace().layout_state();
        layouts.pane_layout(tab_id, PaneSide::from_index(index)).0
    }
}

impl WorkspaceScopeTab for Tab {
    fn workspace_reading(&self) -> WorkspaceTabReading<'_> {
        let focused = self.focused_side();
        WorkspaceTabReading {
            label: self.core.chip_label(),
            feed_id: &self.core.feed_id,
            symbol: &self.core.symbol,
            layout: super::types::layout_dto(self.canvas.layout),
            focused_side: super::pane_side_dto(focused),
            focused_index: focused.index(),
            split_fraction: self.canvas.split_fraction,
            folds: self.canvas.folds(),
            canvas: quantick_control_handlers::canvas::view(
                &self.canvas.state,
                self.canvas.drawn(),
            ),
        }
    }
    fn visit_panes(&self, visit: &mut dyn FnMut(&mut dyn Iterator<Item = WorkspacePaneRead>)) {
        let drawn = self.drawn_panes();
        visit(&mut self.panes().map(|(pane, side)| WorkspacePaneRead {
            pane_id: pane.id,
            side: super::pane_side_dto(side),
            index: side.index(),
            drawn: drawn.shows(side),
            collapsed: self.canvas.pane_collapsed(side),
        }));
    }
    fn history_reach_running(&self) -> bool {
        self.core.session.history_reach_running()
    }
}
