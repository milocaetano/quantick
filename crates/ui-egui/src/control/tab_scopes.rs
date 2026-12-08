//! The window's read lend: its open tabs, the config, the rail's magnet and
//! the workspace it shows; each tab and the workspace answer the read scopes
//! themselves.
use quantick_control_handlers::OpenTabs;
use quantick_control_handlers::analysis::{AnalysisPaneEntry, AnalysisTab};
use quantick_control_handlers::attention::MarkTab;
use quantick_control_handlers::session::{ReplayReading, SessionTab};
use quantick_control_handlers::trade::TradeDesk;
use quantick_control_handlers::wire::interaction::CursorSnapshot;

use crate::app::control_host::{ControlPort, WorkspaceRuntime};
use crate::config::AppConfig;
use crate::tab::Tab;
use crate::toolrail::ToolRailExt as _;

impl OpenTabs for dyn ControlPort {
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

impl SessionTab for Tab {
    fn symbol(&self) -> &str {
        &self.core.symbol
    }
    fn desk(&self) -> &dyn TradeDesk {
        &self.paper
    }
    fn replay(&self) -> Option<ReplayReading<'_>> {
        let link = self.link.replay.as_ref()?;
        let status = &link.status;
        Some(ReplayReading {
            session: &link.session,
            playing: status.is_playing(),
            finished: status.is_finished(),
            position_ms: status.position_ms(),
            start_ms: status.start_ms(),
            end_ms: status.end_ms(),
            elapsed_ms: status.elapsed_ms(),
            progress: status.progress(),
            speed: status.speed(),
            rewinds: status.rewinds(),
            day_prints: link.day_prints(),
        })
    }
}

impl AnalysisTab for Tab {
    fn analysis_panes(&self) -> Vec<AnalysisPaneEntry<'_>> {
        self.panes()
            .map(|(pane, side)| AnalysisPaneEntry {
                side: super::pane_side_dto(side),
                pane,
            })
            .collect()
    }
}

impl MarkTab for Tab {
    fn cursor_snapshot(&self, tab_id: u64, config: &AppConfig) -> CursorSnapshot {
        super::interaction::cursor_snapshot(self, tab_id, config)
    }
}

impl quantick_control_handlers::chart_context::ArmedTab for Tab {
    fn armed_on(
        &self,
        pane_id: u64,
    ) -> Vec<quantick_session::strategy_reading::ArmedReading<crate::drawings::DrawingId>> {
        self.core.market.strategies.readings(pane_id)
    }
}
