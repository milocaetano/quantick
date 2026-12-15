//! The window's reads for `quantick_control_handlers::workspace`: its market
//! windows, clock, history settings, workspace book and layout strip; each
//! tab answers its own canvas and panes in
//! `quantick_control_handlers::tab_doors`.

use quantick_control_handlers::workspace::{WorkspaceScopePort, WorkspaceWindowReading};

use crate::app::control_host::ControlPort;
use crate::pane::PaneSide;

impl WorkspaceScopePort for dyn ControlPort {
    fn workspace_window(&self) -> WorkspaceWindowReading<'_> {
        let health = self.health_reads();
        let (save_on_exit, performance_readings_visible) = health.workspace_flags();
        WorkspaceWindowReading {
            windows: self.market_windows(),
            timezone: self.chrome_reads().timezone(),
            save_on_exit,
            performance_readings_visible,
            history: health.history(),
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
