//! The saved workspace put back on the window, at startup and when a bundle
//! import reloads it: the arrangement's restore effects carried out over the
//! [`ArrangementAdapter`]. A saved market opens on the feed the shell spawns:
//! the shell lends the spawn, and the plan check and the adopt stay here.

use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::viewport::DEFAULT_PX_PER_BAR;
use quantick_session::pane_layers::FlowLayers;
use quantick_session::tab::{CanvasCollapseRestore, LegendFold};
use quantick_session::tab_shell::TabShell;
use quantick_stores::config::{AppConfig, ProviderKind};
use quantick_stores::ui_state;
use quantick_ui_model::tab_record::SavedFocusExt;
use quantick_workspace::arrangement::{RestoreEffect, RestoreMode, Transition};
use quantick_workspace::arrangement_document::{SavedChrome, SavedTab};
use quantick_workspace::canvas_layout::CanvasLayout;
use quantick_workspace::workspace_document::Workspace;

use crate::arrangement_adapter::{ArrangementAdapter, ArrangementChrome};
use crate::metrics::instant_now;

impl<S: TabShell + 'static, C: ArrangementChrome<S>> ArrangementAdapter<'_, S, C>
where
    S::Flow: FlowLayers,
{
    /// Open `feed_id`/`symbol` in a new tab on the feed `spawn` starts for
    /// it, and make it active; on `opening` when a restore planned the place.
    ///
    /// Opening a market a tab already holds is allowed — two views of one
    /// book are a legitimate thing to want. For MetaTrader that means two
    /// listeners on one port, and the second one loses the bind: that tab
    /// shows the bridge's own bind-failure notice, which is the honest answer
    /// and the reason `[metatrader.ports]` maps a port per symbol.
    pub fn open_market(
        &mut self,
        feed_id: String,
        symbol: String,
        spec: Option<BarConfiguration>,
        opening: Option<Transition>,
        mut spawn: impl FnMut(&AppConfig, ProviderKind, &str, &str) -> S::Handle,
    ) {
        if let Some(plan) = &opening
            && let Err(error) = self.tabs.validate_transition(plan)
        {
            tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "TAB_OPEN_STALE_PLAN", ?error, action = "refuse_open", "the opening plan is no longer current");
            return;
        }
        let Some(provider) = self.config.provider_of(&feed_id) else {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "TAB_OPEN_UNKNOWN_FEED",
                feed = %feed_id,
                action = "ignore_request",
                "asked to open a feed the config does not have"
            );
            return;
        };
        let handle = spawn(self.config, provider, &feed_id, &symbol);
        match opening {
            Some(plan) => self.adopt_planned_tab(feed_id, symbol, handle, spec, plan),
            None => self.adopt_tab(feed_id, symbol, handle, spec),
        }
    }

    /// Put `workspace`'s tabs and chrome on the window, opening each saved
    /// market on what `spawn` starts.
    pub fn restore_workspace(
        &mut self,
        workspace: Workspace,
        spawn: impl FnMut(&AppConfig, ProviderKind, &str, &str) -> S::Handle,
    ) {
        self.run_restore(
            RestoreMode::StartupOrImport,
            &workspace.tabs,
            workspace.active_tab,
            workspace.chrome.as_ref(),
            Some(&workspace),
            spawn,
        );
        if workspace.is_empty() {
            return;
        }
        let windows = workspace.tabs.iter().map(|tab| tab.window);
        self.tabs
            .restore_windows(&windows.collect::<Vec<_>>(), workspace.active_tab);
        tracing::info!(target: "quantick::app", schema_version = 1_u8,
            event_code = "UI_STATE_RESTORED", path = %self.workspace.files.ui_state_path().display(),
            tabs = self.tabs.len(), active = self.tabs.active_index(),
            save_on_exit = self.workspace.files.session().save_on_exit(), "workspace restored");
    }

    fn run_restore(
        &mut self,
        mode: RestoreMode,
        documents: &[SavedTab],
        active: usize,
        chrome: Option<&SavedChrome>,
        startup: Option<&Workspace>,
        mut spawn: impl FnMut(&AppConfig, ProviderKind, &str, &str) -> S::Handle,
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
                    self.adopt_workspace_settings(startup);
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
                        let (feed, symbol) = (saved.feed.clone(), saved.symbol.clone());
                        self.open_market(feed, symbol, flow, Some(opening), &mut spawn);
                    }
                }
                RestoreEffect::ArrangeSaved { index, target } => {
                    let saved = &documents[index];
                    let bars = ui_state::saved_context_bars(
                        &saved.context_bars,
                        saved.time_bars.as_deref(),
                    );
                    let tab = held(self.tabs.by_id_mut(target.0), "arranged runtime is missing");
                    tab.restore_canvas(
                        CanvasLayout::from(saved.layout),
                        saved.split_fraction,
                        CanvasCollapseRestore {
                            context: saved.context_collapsed,
                            flow: saved.flow_collapsed,
                            heights: &saved.context_heights,
                            collapsed_slots: &saved.context_panes_collapsed,
                        },
                        saved.focus.map(|focus| focus.to_side(saved.focus_slot)),
                        &bars,
                        LegendFold {
                            flow: saved.flow_legend_collapsed,
                            time: saved.time_legend_collapsed,
                        },
                    );
                    // A saved pane opens as it always has; without this line it
                    // takes a new pane's spacing.
                    (tab.flow_pane.model.viewport).open_at_px_per_bar(DEFAULT_PX_PER_BAR);
                    tab.set_opening_layouts(saved.flow_layout, &saved.context_layouts);
                    tab.restore_candle_styles(&saved.candle_styles);
                    tab.link.arm_auto_roll(&tab.core.symbol);
                    let showing = index == active && self.chrome.flow_band_drawn(tab);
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
                    let config = self.config;
                    self.active_tab_mut().core.refresh_chip_label(config);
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

    fn adopt_workspace_settings(&mut self, workspace: &Workspace) {
        if let Some(note) = self.workspace.files.adopt_saved_settings(workspace) {
            self.chrome.note(note, instant_now());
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
            let unknown = self.chrome.set_favorites(&workspace.favorite_tools);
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

#[cfg(test)]
#[path = "workspace_restore_tests.rs"]
mod workspace_restore_tests;
