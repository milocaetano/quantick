//! One frame of the application, as registered stages.
//!
//! Everything [`eframe::App`] does that is not eframe's own
//! bookkeeping runs as the stages of
//! [`FramePlan`], declared below from `quantick_chart_interaction::frame_stages!`: drain the
//! feeds, run the harness hooks, lay the chrome out around the canvas, draw
//! the chart, then the frame tail. The plan declares which stage depends on
//! which, and the declaration is checked when it compiles; the frame loop
//! here walks it and runs one adapter per stage. The order the panels are
//! reserved in *is* the layout, and the plan is where that order lives.
//!
//! Each arm makes one call. The stage's work lives with the owners the
//! window lends: `frame_calls.rs`, `frame_tail.rs` and, for the order a
//! frame settles in, `quantick_ui_model::frame_settlement`. What stays here
//! paints through this module's own children, which never see the window.

use super::frame_tail::settle_paper_panels_where;
use super::layout_wiring::{draw_layout_delete_confirm as delete_confirm, draw_layout_strips};
use super::{GatewayPort as _, frame_calls, resolve_drawing_response};
use crate::shell::EguiShell;
use crate::shell::canvas::draw_canvas;
use crate::strategy_desk;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use quantick_chart_interaction::frame_plan::REPAINT_INTERVAL;
use quantick_chart_interaction::frame_plan::StageScope;
use quantick_chart_interaction::frame_tail_plan::{FrameTailPlan, FrameTailStage};
use quantick_control_wire::{market_palette::show_palette, settings_sections::SettingsSection};
use quantick_session::tab_shell::TabShell as _;
use quantick_shell_runtime::frame_upkeep;
use quantick_shell_runtime::hand_calls::Hand as _;
use quantick_sources::recovery::Stall;
use quantick_ui_model::frame_settlement::{apply_layout_switches, maintain_indicators};
use std::time::Instant;

use eframe::egui;

use crate::dock::DockTab;
use crate::pane;
use crate::shell::canvas::CanvasChrome;
use crate::statusbar;

use super::QuantickApp;
use super::menu_bar::MenuCommand;

// The frame's stages, each harness stage compiled only where its hooks are:
// a default build's plan has none of them, not a no-op arm for each.
quantick_chart_interaction::frame_stages!(harness: any(feature = "harness", test));

mod canvas;
pub(super) mod panels;
mod surfaces;

/// What one stage hands a later one within the same frame. Built on the
/// stack every frame; nothing in it outlives the frame or allocates.
#[derive(Default)]
struct FrameScratch {
    /// The chart background in force when the chrome opened.
    background: Option<egui::Color32>,
    /// This tab's judgement about its own feed, taken once for the frame:
    /// the status line reads it and the canvas corner reads it, and two
    /// readings a millisecond apart could disagree about whether a budget
    /// had run out.
    stall: Option<Stall>,
    /// The tick's one wall-clock reading, as the tabs were told it: the
    /// connection surfaces and the pane headers speak from the same time.
    now_ms: i64,
    status: statusbar::StatusResponse,
    canvas: canvas::CanvasAnswers,
}

/// Only input, paint and the shown tab's consequences, for each viewport, in
/// the plan's order. The pass stops if its window closes under it.
pub(super) fn paint(app: &mut QuantickApp, ui: &mut egui::Ui, now: Instant) {
    let window = app.runtime.tabs.windows().presented();
    let mut scratch = FrameScratch::default();
    let mut tail = Some(FrameTailPlan::stages());
    app.health.window_began(window);
    // On the release's own frame the chart still settles the range.
    if !ui.input(|input| input.pointer.secondary_down() || input.pointer.secondary_released()) {
        let tab = app.runtime.tabs.active_id();
        app.surfaces.drawing_chrome.quick_range().button_up(tab);
    }
    for stage in FramePlan::stages_in(StageScope::Window) {
        if app.runtime.tabs.windows().window(window).is_none() {
            break;
        }
        let spawn = &mut EguiShell::spawn_live;
        crate::popup::note_panel_room(ui);
        app.run_frame_stage(stage, ui, now, &mut scratch, spawn, &mut tail);
        app.health.stage_ended(stage.name(), window);
    }
}

/// Sources, gateway and workers, once a tick, never once per market window:
/// scheduled by the root even when nothing paints.
pub(super) fn process(app: &mut QuantickApp, ctx: &egui::Context, now: Instant) {
    // Every viewport shares this context; the appearance publishes once a frame.
    app.presentation.context = Some(ctx.clone());
    sync_appearance(ctx, &mut app.runtime, &mut app.drawings.presets);
    let told = quantick_shell_runtime::metrics::now(now);
    (app.runtime.tabs.iter_mut()).for_each(|tab| tab.core.now = told);
    run_unpainted(app, ctx, now, StageScope::Tick);
}

/// The tabs no window shows, once, after every window painted; every tab
/// after a tick that painted none.
pub(super) fn settle(app: &mut QuantickApp, ctx: &egui::Context, now: Instant) {
    run_unpainted(app, ctx, now, StageScope::Settle);
}

fn run_unpainted(app: &mut QuantickApp, ctx: &egui::Context, now: Instant, scope: StageScope) {
    let window = app.runtime.tabs.windows().presented();
    for stage in FramePlan::stages_in(scope) {
        run_unpainted_stage(app, stage, ctx, now);
        app.health.stage_ended(stage.name(), window);
    }
}

/// A stage that paints nothing: a tick's own, and what settles after it.
fn run_unpainted_stage(
    app: &mut QuantickApp,
    stage: FrameStage,
    ctx: &egui::Context,
    now: Instant,
) {
    let presented = app.presentation.resolve(&app.runtime, ctx).is_ok();
    if !stage.runs(presented, app.chrome.title_bar.surface.is_home()) {
        return;
    }
    let painted = !app.presentation.native.unpainted;
    match stage {
        FrameStage::RecordFrameTime => app.health.frames.record_frame(now),
        FrameStage::DrainSources => frame_calls::drain_tabs(app),
        FrameStage::ExpireHistoryNotes => frame_calls::expire_history_notes(app, now),
        #[cfg(any(feature = "harness", test))]
        FrameStage::HistoryNoteHook => {
            quantick_shell_runtime::tab_hooks::apply_history_note_hook(
                &mut app.chrome.harness,
                &mut app.runtime.tabs,
            );
        }
        FrameStage::ReplayTrace => {
            super::control_host::lend_gateway(app, |access, app| {
                access.service_replay_trace(app);
            });
        }
        #[cfg(any(feature = "harness", test))]
        FrameStage::TakeMark => frame_calls::take_scenario_mark(app),
        #[cfg(any(feature = "harness", test))]
        FrameStage::AnnotateHooks => super::demo_hooks::apply_control_annotate_hooks(app),
        #[cfg(any(feature = "harness", test))]
        FrameStage::EvidenceHook => super::demo_hooks::apply_control_evidence_hook(app, ctx),
        FrameStage::GatewayService => frame_calls::service_gateway(app, ctx),
        #[cfg(any(feature = "harness", test))]
        FrameStage::ScenarioHooks => super::demo_hooks::apply_scenario_hooks(app),
        FrameStage::WindowHousekeeping => frame_calls::window_housekeeping(app, now, ctx),
        FrameStage::IndicatorSurfaces => frame_calls::service_indicator_requests(app),
        FrameStage::StrategyPopupRequests => surfaces::open_requested_strategy_popups(
            &mut app.runtime.tabs,
            &mut app.surfaces.strategy_popup,
        ),
        FrameStage::IndicatorMaintenance => maintain_indicators(app, ctx),
        FrameStage::LayoutSwitches => apply_layout_switches(app),
        FrameStage::MirrorLoadingWaits => {
            panels::mirror_loading_waits(&app.surfaces.replay_browser, &mut app.runtime.tabs);
        }
        FrameStage::RequestRepaint => ctx.request_repaint_after(REPAINT_INTERVAL),
        FrameStage::BackgroundStrategyCleanup => {
            frame_upkeep::clean_up_unshown_strategies(&mut app.runtime.tabs, painted);
        }
        FrameStage::PlayAlerts => frame_calls::play_alerts(app),
        FrameStage::BackgroundPaperPanels => {
            let (tabs, toast) = (&mut app.runtime.tabs, &mut app.surfaces.toast);
            let shown = frame_upkeep::shown_tabs(tabs, painted);
            settle_paper_panels_where(tabs, toast, now, |id| !shown.contains(&id));
        }
        _ => debug_assert!(false, "{stage:?} paints, so a window runs it"),
    }
}

/// Home's page where the chart would be, with the canvas's answers seeded
/// for the tail.
fn draw_home_canvas_stage(app: &mut QuantickApp, ui: &mut egui::Ui, scratch: &mut FrameScratch) {
    let background = scratch
        .background
        .unwrap_or_else(|| pane::background_color(&app.runtime.style));
    let popup_tab = app.runtime.tabs.active_id();
    scratch.canvas = canvas::CanvasAnswers::seeded(app, popup_tab, &scratch.status);
    app.surfaces
        .drawing_chrome
        .edit()
        .sync_content_editing(&mut app.runtime.tabs);
    if super::home_wiring::draw_stage(
        ui,
        app.runtime
            .bound_mut(&app.presentation.binding)
            .active_tab_mut(),
        background,
        &mut app.surfaces,
    ) {
        _ = app.as_window().invoke(show_palette(false));
    }
}

#[cfg(test)]
impl QuantickApp {
    /// One painted frame as eframe runs it, `logic` then `ui`, so a test can
    /// run a real frame against a headless [`egui::Context`] and read what was
    /// painted.
    pub(super) fn draw_frame(&mut self, ui: &mut egui::Ui, now: Instant) {
        super::native_windows::tick(self, ui.ctx(), now);
        super::native_windows::draw(self, ui, now);
    }

    /// A frame whose tail runs `stages` in the given order: the mutant-order
    /// proof's door, closed to production callers so the plan's `const`
    /// validation cannot be bypassed.
    pub(super) fn draw_frame_test_order(
        &mut self,
        ui: &mut egui::Ui,
        now: Instant,
        spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
        stages: impl IntoIterator<Item = FrameTailStage>,
    ) {
        self.draw_frame_with_tail(ui, now, spawn, stages);
    }

    /// A frame whose own stages run in the given order, behind the same
    /// test-only door as the tail's.
    pub(super) fn draw_frame_stage_test_order(
        &mut self,
        ui: &mut egui::Ui,
        now: Instant,
        spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
        stages: impl IntoIterator<Item = FrameStage>,
    ) {
        self.draw_frame_with_stages(ui, now, spawn, stages, FrameTailPlan::stages());
    }
}

impl QuantickApp {
    fn run_frame_stage<T: IntoIterator<Item = FrameTailStage>>(
        &mut self,
        stage: FrameStage,
        ui: &mut egui::Ui,
        now: Instant,
        scratch: &mut FrameScratch,
        spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
        tail: &mut Option<T>,
    ) {
        let ctx = &ui.ctx().clone();
        let presented = self.presentation.resolve(&self.runtime, ctx).is_ok();
        if !stage.runs(presented, self.chrome.title_bar.surface.is_home()) {
            return;
        }
        // Single-instance surfaces (bar switch, drawing chrome, popovers and
        // dialogs) follow the focused window so painting another detached
        // window cannot wipe their state in the same frame.
        let is_focused = {
            let windows = self.runtime.tabs.windows();
            windows.presented() == windows.focused()
        };
        match stage {
            #[cfg(any(feature = "harness", test))]
            FrameStage::WindowStartupHook => self.chrome.window_startup.apply(ctx),
            FrameStage::TabKeys => self.tab_keys_stage(ctx, scratch, is_focused),
            FrameStage::MarketKeys => {
                if is_focused {
                    frame_calls::handle_market_keys(self, ctx, now);
                }
            }
            FrameStage::MenuBar => self.draw_menu_bar(ui),
            FrameStage::HomeToolbar => super::home_wiring::stand_in_for_toolbar(self),
            FrameStage::Toolbar => super::chrome::toolbar::draw(self, ui),
            FrameStage::IndicatorDialogs => {
                if is_focused {
                    self.indicator_wiring().draw_indicator_surfaces(ctx);
                }
            }
            FrameStage::Surfaces => {
                if is_focused {
                    self.draw_surface_stage(ui, now);
                }
            }
            FrameStage::StatusLine => self.draw_status_line(ui, scratch),
            FrameStage::LayoutDialogs => {
                if is_focused {
                    delete_confirm(&mut self.layout_adapter(), ctx);
                }
            }
            FrameStage::ReplayBrowser => self.draw_replay_browser_stage(ui, is_focused),
            FrameStage::DrawingRail => self.draw_drawing_rail_stage(ui),
            FrameStage::Dock => self.draw_dock_stage(ui),
            FrameStage::PinnedInspector => {
                if is_focused {
                    self.draw_pinned_inspector_stage(ui, now);
                }
            }
            FrameStage::FeedSwitch => frame_calls::apply_feed_switch(self),
            FrameStage::HomeCanvas => draw_home_canvas_stage(self, ui, scratch),
            FrameStage::Canvas => self.draw_canvas_stage(ui, scratch),
            FrameStage::DrawingChrome => {
                if is_focused {
                    frame_calls::drawing_chrome(self, ctx, now, scratch.canvas.begin_text_edit);
                }
            }
            FrameStage::StrategyCleanup => self.active_tab_mut().apply_strategy_cleanup(),
            FrameStage::Tail => {
                if let Some(tail) = tail.take() {
                    let _unsupported = self.run_frame_tail(ctx, now, &scratch.canvas, spawn, tail);
                }
            }
            _ => run_unpainted_stage(self, stage, ctx, now),
        }
    }

    /// The chart background, then the keyboard claims: none while the app asks a
    /// question, else the surfaces', then the tab keys, which may enter or leave Home.
    fn tab_keys_stage(
        &mut self,
        ctx: &egui::Context,
        scratch: &mut FrameScratch,
        is_focused: bool,
    ) {
        scratch.background = Some(pane::background_color(&self.runtime.style));
        super::home_wiring::observe_market(&self.runtime.tabs, &mut self.chrome.title_bar.surface);
        if !super::native_windows::question_up(self) {
            super::menu_bar::order_keys::drop_held_buttons(ctx);
            if is_focused {
                self.surfaces.capture_keyboard(ctx);
            }
            self.handle_tab_keys(ctx);
        }
    }

    fn draw_drawing_rail_stage(&mut self, ui: &mut egui::Ui) {
        let response = panels::draw_drawing_rail(ui, &mut self.surfaces, &mut self.runtime.tabs);
        frame_calls::settle_drawing_rail(self, response);
    }

    fn draw_pinned_inspector_stage(&mut self, ui: &mut egui::Ui, now: Instant) {
        let (drawings, tabs) = (&self.drawings, &self.runtime.tabs);
        let ask = panels::draw_pinned_inspector(ui, drawings, &mut self.surfaces, tabs);
        resolve_drawing_response(self, ask, now);
    }

    /// The registered surfaces, then what they asked for. The environment is
    /// built after the indicator dialogs, and that placement is load-bearing:
    /// the preview watermark reads whether a settings dialog is previewing an
    /// unapplied draft, and drawing that dialog is what sets it — built
    /// before, the banner would reach the screen a frame after the legend
    /// chip that says the same thing. Two surfaces the trader reads as one is
    /// this repo's own bug class.
    fn draw_surface_stage(&mut self, ui: &mut egui::Ui, now: Instant) {
        let palette = &self.surfaces.market_palette.model_state;
        let query = palette.open.as_ref().map(|open| open.query().to_owned());
        let hooks = self.surfaces.hooks_pending();
        let field = self.surfaces.replay_browser.view.picker.is_some();
        let listed = frame_upkeep::palette_markets;
        let markets = listed(self.as_window(), hooks, query.as_deref(), field);
        let markets = markets.map(std::sync::Arc::new);
        // On Home too: a save over a version that lands under the quit
        // question is refused once.
        let close = &self.chrome.window_menu.tab_workspace.close;
        self.surfaces.script_editor.model_state.covered = close.script_question().is_some();
        let late = surfaces::draw_surfaces(
            ui.ctx(),
            now,
            &mut self.surfaces,
            surfaces::SurfaceOwners {
                alerts: &self.runtime.alerts,
                display_offset_minutes: self.runtime.tz.minutes(),
                indicators: &mut self.runtime.indicators,
                store: self.runtime.workspace.files.layouts_mut(),
                alert_failure: self.audio.alert_failure.as_deref(),
                style: &self.runtime.style,
                footprint_config: &self.runtime.footprint_config,
                tabs: &mut self.runtime.tabs,
                markets: markets.as_ref(),
            },
        );
        frame_calls::apply_late_effects(self, late);
    }

    fn draw_status_line(&mut self, ui: &mut egui::Ui, scratch: &mut FrameScratch) {
        let ctx = &ui.ctx().clone();
        let now_ms = self.active_tab().core.now.wall_ms;
        scratch.now_ms = now_ms;
        scratch.stall = self.active_tab().stall_at(&self.config, now_ms);
        let stall = scratch.stall.as_ref();
        panels::observe_connections(ctx, &mut self.runtime.tabs, &self.config, now_ms, stall);
        let open =
            self.surfaces.feed_notice.model_state.open() == Some(self.runtime.tabs.active_id());
        let tab = &self.runtime.tabs[self.runtime.tabs.active_index()];
        let lead = statusbar::StatusLead::of(tab, stall, now_ms, open);
        let runtime = self.runtime.bound(&self.presentation.binding);
        let model =
            quantick_shell_runtime::status_model::status_model(&self.health, runtime, &self.config);
        scratch.status = statusbar::draw(ui, &model, self.runtime.tz, &lead);
        if scratch.status.open_display_settings {
            let display = MenuCommand::settings(SettingsSection::Display);
            super::menu_bar::apply_menu_command_on(self, ctx, display);
            ctx.request_repaint();
        }
        if scratch.status.open_trading_tab {
            self.surfaces.dock.open_tab(DockTab::Trading);
        }
    }

    fn draw_replay_browser_stage(&mut self, ui: &mut egui::Ui, focused: bool) {
        let (asked, tabs, config) = (&mut self.chrome.windows, &self.runtime.tabs, &self.config);
        let chart = focused.then(|| tabs.active_id());
        let surface = &mut self.chrome.title_bar.surface;
        let surfaces = &mut self.surfaces;
        let action = panels::draw_replay_browser(ui, surfaces, tabs, config, asked, chart, surface);
        frame_calls::settle_replay_browser(self, action);
    }

    fn draw_dock_stage(&mut self, ui: &mut egui::Ui) {
        let rail = strategy_desk::settle(self.surfaces.dock.tab(), self.as_window(), ui.ctx());
        let open = self.surfaces.dock.tab() == Some(DockTab::Plugins);
        let dark = crate::theme::get(ui.ctx()).resolved.dark;
        let plugins = quantick_shell_runtime::plugin_panel::shown(self.as_window(), open, dark);
        if plugins.as_ref().is_some_and(|shown| shown.raise) {
            self.surfaces.dock.open_tab(DockTab::Plugins);
        }
        let tabs = (rail.as_ref(), plugins.as_ref());
        let dock = panels::draw_dock(ui, &mut self.surfaces, &mut self.runtime, tabs);
        frame_calls::settle_dock(self, ui, dock)
    }

    /// The chart takes whatever the panels left.
    fn draw_canvas_stage(&mut self, ui: &mut egui::Ui, scratch: &mut FrameScratch) {
        // Read before the canvas borrows the tabs, and answered after it
        // lets go.
        let popup_tab = self.runtime.tabs.active_id();
        let mut answered = None;
        let mut answers = canvas::CanvasAnswers::seeded(self, popup_tab, &scratch.status);
        // The layer menu offers what this source can produce, and the
        // footprint legend carries the side-honesty label: both resolved once
        // here rather than per pane, per entry, inside the canvas.
        let bar_progress = self.runtime.layout_state().bar_progress_on(popup_tab);
        // Told before the canvas paints, not after: the object holding the
        // words the editor is showing must stand down on the *same* frame,
        // or the note flashes its placeholder under the field for one.
        let (background, capabilities, side_inferred) = canvas::prepare(
            &mut self.runtime.tabs,
            &mut self.surfaces,
            &self.config,
            &self.runtime.style,
            scratch.background,
        );
        let kill = self.runtime.kill_notice().map(|kill| kill.status);
        let (stall, now_ms) = (scratch.stall.as_ref(), scratch.now_ms);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(background))
            .show(ui, |ui| {
                let area = ui.available_rect_before_wrap();
                let active = self.runtime.tabs.active_index();
                // The active index always resolves; if it ever did not, this
                // frame leaves the canvas unpainted rather than crash.
                let Some((tab, panel_folds)) = self.runtime.tabs.with_panel_folds(active) else {
                    return;
                };
                let mut chrome = CanvasChrome {
                    surfaces: &mut self.surfaces,
                    presets: &self.drawings.presets,
                    begin_text_edit: &mut answers.begin_text_edit,
                    style: &self.runtime.style,
                    tz: self.runtime.tz,
                    capabilities,
                    side_inferred,
                    bar_progress,
                    footprint: &mut self.runtime.footprint_config,
                    settings: self.runtime.workspace.files.canvas_settings(),
                    panel_folds,
                    alerts: &self.runtime.alerts.core.book,
                    kill,
                };
                let lines = draw_canvas(tab, popup_tab, ui, area, &mut chrome);
                // Each docked chart published its rectangle during the canvas
                // draw. Lay its layout button or open strip over it now, while
                // those exact same-frame rectangles are available.
                draw_layout_strips(self, ui);
                super::canvas_wiring::finish_canvas(self, ui, lines);
                // The grid, the indicator state and the price tag's progress
                // belong to the window or the market, not to the pane whose
                // menu switched them.
                self.layers().apply_actions(None);
                let tab = &self.runtime.tabs[self.runtime.tabs.active_index()];
                canvas::overlays(
                    &mut self.surfaces.feed_notice,
                    ui,
                    area,
                    tab,
                    &self.config,
                    (stall, now_ms),
                    &mut answers,
                );
                // One of its own layer or window painted it there, over its bars.
                answered = if tab.pane(tab.strip_side()).frame.docked {
                    crate::lock_strip::draw(ui, tab, self.runtime.tz)
                } else {
                    tab.ui.floats.answered.take()
                };
            });
        scratch.canvas = answers;
        if let Some((question, yes)) = answered {
            quantick_shell_runtime::lock_window::answer(self.as_window(), &question, yes);
        }
    }

    fn run_frame_tail(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        answers: &canvas::CanvasAnswers,
        spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
        stages: impl IntoIterator<Item = FrameTailStage>,
    ) -> Vec<crate::surfaces::SurfaceResponse> {
        let presented = self.presentation.resolve(&self.runtime, ctx).is_ok();
        let input = super::frame_tail::FrameTailInput {
            presentation: presented.then_some(ctx),
            now,
            tz: self.runtime.tz,
            notice_action: answers.notice_action.clone(),
            popup_tab: answers.popup_tab,
            chip_clicked: answers.chip_clicked,
            dismissed: answers.dismissed,
            drawn: answers.drawn,
        };
        let tail = super::frame_tail::run(
            super::frame_tail::FrameTailOwners {
                tabs: &mut self.runtime.tabs,
                config: &self.config,
                surfaces: &mut self.surfaces,
                drawn: &mut self.chrome.feed_drawn,
            },
            &input,
            &mut self.runtime.workspace,
            spawn,
            stages,
        );
        frame_calls::settle_tail(self, tail)
    }
}

#[cfg(test)]
impl QuantickApp {
    /// The status line's model, as the status stage reads it.
    pub(super) fn status_model(&self) -> crate::statusbar::StatusModel {
        let runtime = self.runtime.bound(&self.presentation.binding);
        quantick_shell_runtime::status_model::status_model(&self.health, runtime, &self.config)
    }

    /// The health line, as the housekeeping stage emits it.
    pub(super) fn maybe_emit_summary(&mut self, now: Instant, ctx: &egui::Context) {
        frame_calls::emit_summary(self, now, ctx);
    }

    /// Exercise the real tail interpreter and recipient without unrelated frame IO.
    pub(super) fn run_report_tail_test(
        &mut self,
        ctx: &egui::Context,
        stages: impl IntoIterator<Item = FrameTailStage>,
    ) -> Vec<crate::surfaces::SurfaceResponse> {
        self.run_frame_tail(
            ctx,
            Instant::now(),
            &canvas::CanvasAnswers::default(),
            &mut |_, _, _, _| panic!("paper tail must not spawn a feed"),
            stages,
        )
    }

    fn draw_frame_with_tail(
        &mut self,
        ui: &mut egui::Ui,
        now: Instant,
        spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
        tail: impl IntoIterator<Item = FrameTailStage>,
    ) {
        self.draw_frame_with_stages(ui, now, spawn, FramePlan::stages(), tail);
    }

    /// Run `stages` in the order given. Production passes the validated
    /// plan; tests replay a swapped order through these same adapters, via
    /// the `#[cfg(test)]` door, to show the harm the declared dependencies
    /// prevent.
    fn draw_frame_with_stages<T: IntoIterator<Item = FrameTailStage>>(
        &mut self,
        ui: &mut egui::Ui,
        now: Instant,
        spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
        stages: impl IntoIterator<Item = FrameStage>,
        tail: T,
    ) {
        let ctx = &ui.ctx().clone();
        self.presentation.context = Some(ctx.clone());
        sync_appearance(ctx, &mut self.runtime, &mut self.drawings.presets);
        let mut scratch = FrameScratch::default();
        let mut tail = Some(tail);
        for stage in stages {
            crate::popup::note_panel_room(ui);
            self.run_frame_stage(stage, ui, now, &mut scratch, spawn, &mut tail);
        }
    }
}

/// Publish already-validated per-owner defaults before any frame operation creates or paints objects.
pub(super) fn sync_appearance(
    ctx: &egui::Context,
    runtime: &mut super::workspace_runtime::WorkspaceRuntime,
    presets: &mut quantick_drawings::presets::PresetStore,
) {
    crate::theme::sync(ctx, &runtime.appearance);
    quantick_shell_runtime::workspace_owners::sync_appearance(runtime, presets);
}
