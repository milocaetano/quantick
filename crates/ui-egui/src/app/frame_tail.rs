//! Execute the fixed end-of-frame plan against its actual feature owners.
use super::arrangement_host::ArrangementHost;
use super::paper_wiring::panel_effects::{begin_paper_panel_effects, finish_paper_panel_effects};
use crate::{
    feed_notice,
    surfaces::{
        BorrowedSurfaceEnv, PaperPanelEnv, SurfaceResponse, Surfaces, ToastSurface, ViewContext,
    },
};
use eframe::egui;
use quantick_chart_interaction::frame_tail_plan::FrameTailStage;
use quantick_control_handlers::recovery::reloaded;
use quantick_control_wire::recovery::RecoveryResult;
use quantick_engine::civil::TzOffset;
use quantick_stores::config::AppConfig;
use std::time::Instant;

pub(super) struct FrameTailOwners<'a> {
    pub tabs: &'a mut super::arrangement_host::ArrangementHost,
    pub config: &'a AppConfig,
    pub surfaces: &'a mut Surfaces,
    pub drawn: &'a mut quantick_ui_model::feed_notice::Drawn<egui::Rect>,
}
pub(super) struct FrameTailInput<'a> {
    /// Available only for the workspace's currently bound native view.
    pub presentation: Option<&'a egui::Context>,
    pub now: Instant,
    pub tz: TzOffset,
    pub notice_action: feed_notice::NoticeAction,
    pub popup_tab: u64,
    pub chip_clicked: bool,
    pub dismissed: bool,
    pub drawn: quantick_ui_model::feed_notice::Drawn<egui::Rect>,
}
impl FrameTailOwners<'_> {
    fn execute_settling(
        &mut self,
        input: &FrameTailInput<'_>,
        spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
        stage: FrameTailStage,
        settle: fn(&mut ArrangementHost, &mut ToastSurface, Instant),
        reload: &mut Option<RecoveryResult>,
    ) -> SurfaceResponse {
        if stage.needs_presentation() && input.presentation.is_none() {
            return SurfaceResponse::default();
        }
        match stage {
            FrameTailStage::ApplyNoticeAction => {
                let (id, active) = (self.tabs.active_id(), self.tabs.active_index());
                let tab = self.tabs.runtime_mut(active);
                match &input.notice_action {
                    feed_notice::NoticeAction::None => {}
                    feed_notice::NoticeAction::Reconnect => {
                        let _ = tab.reconnect_feed_with_spawn(self.config, spawn);
                    }
                    feed_notice::NoticeAction::Reload => {
                        let respawned = tab.reload_feed_with_spawn(self.config, spawn);
                        *reload = Some(reloaded(id, tab.core.symbol.clone(), respawned));
                    }
                    // Run where the drawings it carries are reachable.
                    feed_notice::NoticeAction::Roll(to) => tab.link.auto_roll.press(to),
                }
            }
            FrameTailStage::SettlePaperPanels => {
                settle(self.tabs, &mut self.surfaces.toast, input.now)
            }
            FrameTailStage::DrawPaperReport => {
                let Some(ctx) = input.presentation else {
                    return SurfaceResponse::default();
                };
                let tab = self.tabs.runtime_mut(self.tabs.active_index());
                let mut env = BorrowedSurfaceEnv::Paper(PaperPanelEnv {
                    replay: tab.link.replay.as_ref(),
                    paper: &mut tab.paper,
                    timezone: input.tz,
                    facts: Default::default(),
                });
                return self.surfaces.draw_slot_unscoped_with_env(
                    quantick_ui_model::Slot::FrameTailPaperPanels,
                    &mut ViewContext { ctx, ui: None },
                    Some(&mut env),
                );
            }
            FrameTailStage::PublishFeedPopup => {
                *self.drawn = input.drawn;
                self.surfaces
                    .feed_notice
                    .update(quantick_ui_model::feed_notice::Intent::Settle {
                        tab: input.popup_tab,
                        chip_clicked: input.chip_clicked,
                        offline: input.drawn.chip.is_some(),
                        dismissed: input.dismissed,
                        action_taken: input.notice_action != feed_notice::NoticeAction::None,
                    });
            }
        }
        SurfaceResponse::default()
    }
}

#[cfg(test)]
impl FrameTailOwners<'_> {
    /// Legacy owner-level tests settle all accounts; full app tests use run_frame_tail.
    pub fn execute(
        mut self,
        input: FrameTailInput<'_>,
        spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
        stages: impl IntoIterator<Item = FrameTailStage>,
    ) -> Vec<SurfaceResponse> {
        let mut responses = Vec::new();
        for stage in stages {
            let response =
                self.execute_settling(&input, spawn, stage, settle_paper_panels, &mut None);
            if response != SurfaceResponse::default() {
                responses.push(response);
            }
        }
        responses
    }
}

/// Settle every account; watched acknowledgement wins, else first background.
#[cfg(test)]
pub(super) fn settle_paper_panels(
    tabs: &mut super::arrangement_host::ArrangementHost,
    toast: &mut ToastSurface,
    now: Instant,
) {
    settle_paper_panels_where(tabs, toast, now, |_| true);
}

pub(super) fn settle_active_paper_panel(
    tabs: &mut super::arrangement_host::ArrangementHost,
    toast: &mut ToastSurface,
    now: Instant,
) {
    let active = tabs.active_id();
    settle_paper_panels_where(tabs, toast, now, |id| id == active);
}

/// The tab each window shows.
fn shown(tabs: &ArrangementHost) -> Vec<u64> {
    let windows = tabs.windows();
    let selected = windows.windows().iter().map(|window| window.selected().0);
    selected.collect()
}

pub(super) fn settle_background_paper_panels(
    tabs: &mut ArrangementHost,
    toast: &mut ToastSurface,
    now: Instant,
) {
    let shown = shown(tabs);
    settle_paper_panels_where(tabs, toast, now, |id| !shown.contains(&id));
}

/// Cancels for the disarmed bots of the tabs no window shows.
pub(super) fn clean_up_background_strategies(tabs: &mut ArrangementHost) {
    let shown = shown(tabs);
    for (id, tab) in tabs.iter_with_ids_mut() {
        if !shown.contains(&id) {
            tab.apply_strategy_cleanup();
        }
    }
}

fn settle_paper_panels_where(
    tabs: &mut super::arrangement_host::ArrangementHost,
    toast: &mut ToastSurface,
    now: Instant,
    include: impl Fn(u64) -> bool,
) {
    let active = tabs.active_index();
    let settled = tabs
        .iter_with_ids_mut()
        .enumerate()
        .filter(|(_, (id, _))| include(*id))
        .filter_map(|(index, (_, tab))| {
            tab.paper.settle();
            let message = tab.paper.take_toast()?;
            Some((index, tab.core.symbol.as_str(), message))
        });
    let (watched, background) = quantick_ui_model::toast::pick_settlement(active, settled);
    if let Some(message) = background {
        crate::surfaces::toast::note(toast, message, now);
    }
    if let Some(message) = watched {
        crate::surfaces::toast::note(toast, message, now);
    }
}

/// What the tail leaves the window: the responses no stage took, and the popup's reload if it ran.
pub(super) type TailOutcome = (Vec<SurfaceResponse>, Option<RecoveryResult>);

/// Run the fixed tail while lending each stage its owners only until it returns.
pub(super) fn run(
    mut owners: FrameTailOwners<'_>,
    input: &FrameTailInput<'_>,
    workspace: &mut quantick_shell_runtime::workspace_store::WorkspaceStore,
    spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
    stages: impl IntoIterator<Item = FrameTailStage>,
) -> TailOutcome {
    let (mut unsupported, mut reload) = (Vec::new(), None);
    for stage in stages {
        let settle = settle_active_paper_panel;
        let response = owners.execute_settling(input, spawn, stage, settle, &mut reload);
        // Temporary owners/domain borrows have ended before host execution.
        match begin_paper_panel_effects(owners.tabs, &mut owners.surfaces.replay_browser, response)
        {
            Ok(paper) => finish_paper_panel_effects(owners.tabs, owners.config, workspace, paper),
            Err(response) => unsupported.push(*response),
        }
    }
    (unsupported, reload)
}
