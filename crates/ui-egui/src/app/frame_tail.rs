//! Execute the fixed end-of-frame plan against its actual feature owners.
use super::arrangement_host::ArrangementHost;
use super::paper_panel_effects::{begin_paper_panel_effects, finish_paper_panel_effects};
use crate::{
    feed_notice,
    surfaces::{
        BorrowedSurfaceEnv, PaperPanelEnv, SurfaceResponse, Surfaces, ToastSurface, ViewContext,
    },
};
use eframe::egui;
use quantick_chart_interaction::frame_tail_plan::FrameTailStage;
use quantick_control_wire::recovery::RecoveryResult;
use quantick_engine::civil::TzOffset;
use quantick_paper::account::ToastKind;
use quantick_shell_runtime::frame_upkeep;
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
                        let ok = tab.reload_feed_with_spawn(self.config, spawn);
                        *reload = Some(RecoveryResult::reloaded(id, tab.core.symbol.clone(), ok));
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
                // Single-instance feed popup follows the focused window.
                let windows = self.tabs.windows();
                if windows.presented() != windows.focused() {
                    return SurfaceResponse::default();
                }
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
    // Still what this pass painted: the notes below are for the next one.
    if let Some((kind, words)) = toast.model_state.shown() {
        let tab = tabs.runtime_mut(tabs.active_index());
        tab.paper.toast_painted(kind, words);
    }
    settle_paper_panels_where(tabs, toast, now, |id| id == active);
}

pub(super) fn settle_paper_panels_where(
    tabs: &mut super::arrangement_host::ArrangementHost,
    toast: &mut ToastSurface,
    now: Instant,
    include: impl Fn(u64) -> bool,
) {
    let (watched, background) = frame_upkeep::settle_paper(tabs, include);
    for notice in [background, watched].into_iter().flatten() {
        match notice.kind {
            ToastKind::PressAgain => crate::surfaces::toast::warn(toast, notice.words, now),
            ToastKind::Note => crate::surfaces::toast::note(toast, notice.words, now),
        }
    }
}

/// What the tail leaves the window: the responses no stage took, and the popup's reload if it ran.
pub(super) type TailOutcome = (Vec<SurfaceResponse>, Option<RecoveryResult>, bool);

/// Run the fixed tail while lending each stage its owners only until it returns.
pub(super) fn run(
    mut owners: FrameTailOwners<'_>,
    input: &FrameTailInput<'_>,
    workspace: &mut quantick_shell_runtime::workspace_store::WorkspaceStore,
    spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
    stages: impl IntoIterator<Item = FrameTailStage>,
) -> TailOutcome {
    let (mut unsupported, mut reload, mut close) = (Vec::new(), None, false);
    for stage in stages {
        let settle = settle_active_paper_panel;
        let response = owners.execute_settling(input, spawn, stage, settle, &mut reload);
        // Temporary owners/domain borrows have ended before host execution.
        match begin_paper_panel_effects(owners.tabs, &mut owners.surfaces.replay_browser, response)
        {
            Ok(paper) => close |= finish_paper_panel_effects(owners.tabs, workspace, paper),
            Err(response) => unsupported.push(*response),
        }
    }
    (unsupported, reload, close)
}
