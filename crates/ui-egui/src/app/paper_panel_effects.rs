//! The window's side of the paper panel's effects: the two ports
//! `quantick_ui_model::dock::PaperPanelEffects` drives in its order, over the
//! arrangement, the replay browser, the config and the workspace store.
use crate::app::{arrangement_host::ArrangementHost, replay_and_history};
use crate::replay_view::ReplayAction;
use crate::surfaces::replay_browser::{ReplayBrowser, ReplayBrowserExt as _};
use quantick_paper::report::session_edit::JournalEdit;
use quantick_shell_runtime::paper_account::apply_journal_edit_across;
use quantick_shell_runtime::workspace_runtime::PaperSettingsAdapter;
use quantick_ui_model::dock::{PaperPanelOpen, PaperPanelSettle};

/// The same recipient surrounds both Dock and tail painting, borrowing only
/// the account collection and browser that its prefix can affect.
pub(in crate::app) fn begin_paper_panel_effects(
    tabs: &mut ArrangementHost,
    browser: &mut ReplayBrowser,
    response: crate::surfaces::SurfaceResponse,
) -> Result<crate::surfaces::PaperPanelEffects, Box<crate::surfaces::SurfaceResponse>> {
    let mut paper = response.into_paper_panel()?;
    paper.begin(&mut Open(tabs, browser));
    Ok(paper)
}

pub(in crate::app) fn finish_paper_panel_effects(
    tabs: &mut ArrangementHost,
    config: &quantick_stores::config::AppConfig,
    workspace: &mut quantick_shell_runtime::workspace_store::WorkspaceStore,
    response: crate::surfaces::PaperPanelEffects,
) {
    response.finish(&mut Settle(
        PaperSettingsAdapter { tabs, workspace },
        config,
    ));
}

struct Open<'a>(&'a mut ArrangementHost, &'a mut ReplayBrowser);

impl PaperPanelOpen for Open<'_> {
    fn apply_journal_edit(&mut self, edit: &JournalEdit) {
        step("journal-fanout");
        let _ = apply_journal_edit_across(self.0, edit);
    }
    fn open_replay_browser(&mut self) {
        step("replay-browser");
        self.1.open_browser();
    }
}

struct Settle<'a>(
    PaperSettingsAdapter<'a, crate::shell::EguiShell>,
    &'a quantick_stores::config::AppConfig,
);

impl Settle<'_> {
    fn active(&mut self) -> &mut crate::shell::Tab {
        let tabs = &mut *self.0.tabs;
        tabs.runtime_mut(tabs.active_index())
    }
}

impl PaperPanelSettle for Settle<'_> {
    fn close_replay(&mut self) {
        step("close-replay");
        let config = self.1;
        // A click that lost its slot has the trader's next click behind
        // it; only the one-shot hook cares about the answer.
        let _ = replay_and_history::apply_replay_action(self.active(), config, ReplayAction::Close);
    }
    fn navigate_to_trade(&mut self, opened: i64, closed: i64, loud: bool) {
        step("navigation");
        crate::app::frame::panels::center_flow_on_trade(self.active(), opened, closed, loud);
    }
    fn open_trades_dir_picker(&mut self) {
        step("trades-picker-open");
        self.0.open_trades_dir_picker();
    }
    fn share_pending(&mut self) {
        step("shared-settings");
        self.0.share_pending();
    }
}

#[cfg(test)]
use paper_panel_steps::record as step;
#[cfg(not(test))]
fn step(_: &'static str) {}

/// Observe actual recipient checkpoints without replacing any host operation.
/// A port checkpoint records the effect being carried out.
#[cfg(test)]
#[path = "panel_effects_tests.rs"]
pub(in crate::app) mod paper_panel_steps;
