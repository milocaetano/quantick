//! The window's reads for `quantick_control_handlers::workspace`: its market
//! windows, clock, history settings, workspace book and layout strip; each
//! tab answers its own canvas and panes in
//! `quantick_control_handlers::tab_doors`.

use quantick_control_handlers::workspace::{WorkspaceScopePort, WorkspaceWindowReading};
use quantick_control_wire::settings_sections::SettingSwitch;

use crate::app::control_host::ControlPort;
use crate::pane::PaneSide;

impl WorkspaceScopePort for dyn ControlPort {
    fn workspace_window(&self) -> WorkspaceWindowReading<'_> {
        let health = self.health_reads();
        WorkspaceWindowReading {
            windows: self.market_windows(),
            timezone: self.chrome_reads().timezone(),
            save_on_exit: health.save_on_exit(),
            performance_readings_visible: (self.workspace().switches)
                .on(SettingSwitch::PerfReadings),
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
