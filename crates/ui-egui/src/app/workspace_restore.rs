//! Synchronous imperative restore effects driven by the headless arrangement owner.
use super::arrangement_adapter::ArrangementAdapter;
use super::saved_context_intervals;
use quantick_session::tab::LegendFold;
use quantick_shell_runtime::metrics::instant_now;
use quantick_stores::ui_state;
use quantick_ui_model::tab_record::SavedFocusExt;
use quantick_workspace::arrangement::{RestoreEffect, RestoreMode};
use quantick_workspace::canvas_layout::CanvasLayout;

use crate::toolrail::ToolRailExt as _;
impl ArrangementAdapter<'_> {
    pub(super) fn restore_workspace(&mut self, workspace: ui_state::Workspace) {
        self.run_restore(
            RestoreMode::StartupOrImport,
            &workspace.tabs,
            workspace.active_tab,
            workspace.chrome.as_ref(),
            Some(&workspace),
        );
        if workspace.is_empty() {
            return;
        }
        tracing::info!(target: "quantick::app", schema_version = 1_u8,
            event_code = "UI_STATE_RESTORED", path = %self.workspace.files.ui_state_path().display(),
            tabs = self.tabs.len(), active = self.tabs.active_index(),
            save_on_exit = self.workspace.files.session().save_on_exit(), "workspace restored");
    }
    pub(super) fn run_restore(
        &mut self,
        mode: RestoreMode,
        documents: &[ui_state::SavedTab],
        active: usize,
        chrome: Option<&ui_state::SavedChrome>,
        startup: Option<&ui_state::Workspace>,
    ) {
        if let Err(error) = self.tabs.begin_restore(
            mode,
            documents.len(),
            documents
                .first()
                .map(|saved| (saved.feed.as_str(), saved.symbol.as_str())),
            active,
        ) {
            tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "WORKSPACE_RESTORE_REFUSED", ?error, action = "skip_restore", "the saved workspace could not start restoring");
            return;
        }
        loop {
            let step = self.tabs.restore_step();
            let effect = step.effect();
            match effect {
                RestoreEffect::AdoptSettings => {
                    let startup = held(startup, "settings effect without startup settings");
                    self.adopt_workspace_settings(startup)
                }
                RestoreEffect::RestoreChrome => {
                    if let Some(chrome) = chrome {
                        self.restore_chrome(chrome);
                    }
                }
                RestoreEffect::OpenSaved { index, adopt } => {
                    let saved = &documents[index];
                    let flow = ui_state::flow_spec(saved);
                    if let Some(id) = adopt {
                        if let Some(spec) = flow {
                            let tab = held(self.tabs.by_id_mut(id.0), "adopted runtime is missing");
                            tab.flow_pane.set_spec(spec);
                        }
                    } else {
                        let opening = held(
                            self.tabs.plan_restore(&step),
                            "open effect has no insertion plan",
                        );
                        self.open_with_plan(
                            saved.feed.clone(),
                            saved.symbol.clone(),
                            flow,
                            Some(opening),
                        );
                    }
                }
                RestoreEffect::ArrangeSaved { index, target } => {
                    let saved = &documents[index];
                    let intervals =
                        saved_context_intervals(&saved.context_bars, saved.time_bars.as_deref());
                    let tab = held(self.tabs.by_id_mut(target.0), "arranged runtime is missing");
                    tab.restore_canvas(
                        CanvasLayout::from(saved.layout),
                        saved.split_fraction,
                        quantick_session::tab::CanvasCollapseRestore {
                            context: saved.context_collapsed,
                            flow: saved.flow_collapsed,
                            heights: &saved.context_heights,
                            collapsed_slots: &saved.context_panes_collapsed,
                        },
                        saved.focus.map(|focus| focus.to_side(saved.focus_slot)),
                        &intervals,
                        LegendFold {
                            flow: saved.flow_legend_collapsed,
                            time: saved.time_legend_collapsed,
                        },
                    );
                    tab.set_opening_layouts(saved.flow_layout, &saved.context_layouts);
                    tab.restore_candle_styles(&saved.candle_styles);
                    tab.link.arm_auto_roll(&tab.core.symbol);
                    let showing = index == active && crate::orderflow_panel::flow_pane_shown(tab);
                    tab.tape_mut().settings_panel = saved.restored_panel(chrome, showing);
                    self.workspace.files.arrive_saved(target.0, saved);
                }
                RestoreEffect::CloseStale { .. } => {
                    if let Some(plan) = self.tabs.plan_restore(&step) {
                        held(
                            self.close_planned(plan).ok(),
                            "exclusive restore keeps close current",
                        );
                    }
                }
                RestoreEffect::SelectSaved { .. } => {
                    let plan = held(
                        self.tabs.plan_restore(&step),
                        "selection effect has no plan",
                    );
                    self.tabs.commit_selection(plan);
                }
                RestoreEffect::RefreshLabel => {
                    let config = self.config.clone();
                    self.active_tab_mut().core.refresh_chip_label(&config);
                }
                RestoreEffect::Finish => {}
            }
            self.tabs.advance_restore(step);
            if effect == RestoreEffect::Finish {
                break;
            }
        }
        let now = instant_now();
        self.workspace.files.prune_after_restore(documents, now);
    }
    fn adopt_workspace_settings(&mut self, workspace: &ui_state::Workspace) {
        if let Some(note) = self.workspace.files.adopt_saved_settings(workspace) {
            crate::surfaces::toast::note(self.toast, note, instant_now());
        }
        self.refresh_recent_workspaces();
        // Outside the chrome block deliberately: the stars belong to the file,
        // not to the arrangement, so a workspace with nothing else in it still
        // hands the rail back its pinned section.
        //
        // An empty list is silence, not an instruction. The format cannot tell
        // "the trader starred nothing" from "this file predates the field" or
        // "this bundle was written by an install that never saved a cockpit",
        // and this same function restores an *imported* workspace mid-session —
        // where emptying the rail on silence would throw away a curated rail on
        // the strength of a key that was never written. Unstarring the last
        // tool is not lost by this: that click writes the empty list itself,
        // and the rail it would be restored onto is already empty.
        if !workspace.favorite_tools.is_empty() {
            let unknown = self.toolrail.set_favorites(&workspace.favorite_tools);
            if !unknown.is_empty() {
                // Said out loud because the next star click writes the pruned
                // list back over the file: this is the only moment the id
                // still exists anywhere.
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "TOOL_FAVORITE_DROPPED",
                    tools = %unknown.join(","),
                    action = "no_such_drawing_tool",
                    "a starred tool this build does not offer was dropped from the rail"
                );
            }
        }
    }
}

/// A value the restore protocol guarantees at this step. A restore that
/// loses it would leave a half-built workspace, so it stays loud.
#[allow(
    clippy::expect_used,
    reason = "the restore core yields each effect only with the runtime, plan or settings it names; a restore that loses one cannot be finished or undone"
)]
fn held<T>(found: Option<T>, what: &'static str) -> T {
    found.expect(what)
}
