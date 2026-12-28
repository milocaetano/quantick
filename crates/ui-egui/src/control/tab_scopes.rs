//! The window's read lend: its open tabs, the config, the rail's magnet and
//! the workspace it shows. Each tab answers the read scopes in
//! `quantick_control_handlers::tab_doors`, the workspace itself.
use quantick_control_handlers::OpenTabs;

use crate::app::{ControlWindow, control_host::WorkspaceRuntime};
use crate::shell::Tab;
use crate::toolrail::ToolRailExt as _;
use quantick_stores::config::AppConfig;

impl OpenTabs for ControlWindow {
    type Tab = Tab;
    type Workspace = WorkspaceRuntime;
    fn tab_count(&self) -> usize {
        self.tab_reads().tabs().len()
    }
    fn open_tab(&self, index: usize) -> Option<&Tab> {
        self.tab_reads().tab_at(index)
    }
    fn config(&self) -> &AppConfig {
        self.tab_reads().config()
    }
    fn rail_magnet(&self) -> bool {
        self.chrome_reads().tool_rail().magnet()
    }
    fn workspace_reads(&self) -> &WorkspaceRuntime {
        self.workspace()
    }
}
