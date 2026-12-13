//! One frame of the application, as registered stages.
//!
//! Everything [`eframe::App::update`] does that is not eframe's own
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

use super::control_host::ControlWindow;
use super::{FrameCalls as _, GatewayPort as _, resolve_drawing_response};
use crate::strategy_desk;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::surfaces::{AccessPanelEnv, BorrowedSurfaceEnv, ViewContext};
use quantick_chart_interaction::frame_plan::REPAINT_INTERVAL;
use quantick_chart_interaction::frame_plan::StageScope;
use quantick_chart_interaction::frame_tail_plan::{FrameTailPlan, FrameTailStage};
use quantick_control_handlers::market_palette::MarketPaletteOwner;
use quantick_control_handlers::wire::settings_sections::SettingsSection;
use quantick_feed::stall::Stall;
use quantick_ui_model::frame_settlement::{apply_layout_switches, maintain_indicators};
use quantick_ui_model::market_palette::Intent as PaletteUiIntent;
use std::time::Instant;

use eframe::egui;

use crate::dock::DockTab;
use crate::pane;
use crate::statusbar;
use crate::tab::CanvasChrome;

use super::QuantickApp;
use super::menu_bar::MenuCommand;

// The frame's stages, each harness stage compiled only where its hooks are:
// a default build's plan has none of them, not a no-op arm for each.
quantick_chart_interaction::frame_stages!(
    scenario: any(feature = "scenario-harness", test),
    control: any(feature = "control-harness", test),
    scripted: any(feature = "scenario-harness", feature = "drawing-harness", test),
);

mod canvas;
#[cfg(test)]
pub(super) use panels::settle_rail_effects;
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
    /// The one wall-clock reading the connection surfaces share this frame.
    now_ms: i64,
    status: statusbar::StatusResponse,
    canvas: canvas::CanvasAnswers,
}

/// One pass over `scope`: every stage the plan declares there, in its order,
/// through the one executor. A window's pass stops if that window closes
/// under it.
fn run_scope(app: &mut QuantickApp, ui: &mut egui::Ui, now: Instant, scope: StageScope) {
    let window = app.runtime.tabs.windows().presented();
    let mut scratch = FrameScratch::default();
    let mut tail = Some(FrameTailPlan::stages());
    for stage in FramePlan::stages_in(scope) {
        if scope.ends_with_its_window() && app.runtime.tabs.windows().window(window).is_none() {
            break;
        }
        let spawn = &mut quantick_feed::spawn_live;
        app.run_frame_stage(stage, ui, now, &mut scratch, spawn, &mut tail);
    }
}

/// Sources, gateway and workers, once a tick, never once per market window:
/// scheduled by the root even when its native shell is hidden.
pub(super) fn process(app: &mut QuantickApp, ui: &mut egui::Ui, now: Instant) {
    let ctx = &ui.ctx().clone();
    // Every viewport shares this context; the appearance publishes once a frame.
    app.presentation.context = Some(ctx.clone());
    sync_appearance(Some(ctx), &mut app.runtime, &mut app.drawings.presets);
    run_scope(app, ui, now, StageScope::Tick);
}

/// Only input, paint and the shown tab's consequences run for each viewport.
pub(super) fn paint(app: &mut QuantickApp, ui: &mut egui::Ui, now: Instant) {
    run_scope(app, ui, now, StageScope::Window);
}

/// The tabs no window shows, once, after every window painted.
pub(super) fn settle(app: &mut QuantickApp, ui: &mut egui::Ui, now: Instant) {
    run_scope(app, ui, now, StageScope::Settle);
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
        .sync_content_editing(&mut app.runtime.tabs);
    if super::home_wiring::draw_stage(
        ui,
        app.runtime
            .bound_mut(&app.presentation.binding)
            .active_tab_mut(),
        background,
        &mut app.surfaces,
    ) {
        app.surfaces
            .market_palette
            .update(PaletteUiIntent::open("", None));
    }
}

#[cfg(test)]
impl QuantickApp {
    /// A frame whose tail runs `stages` in the given order: the mutant-order
    /// proof's door, closed to production callers so the plan's `const`
    /// validation cannot be bypassed.
    pub(super) fn draw_frame_test_order(
        &mut self,
        ui: &mut egui::Ui,
        now: Instant,
        spawn: &mut crate::tab::LiveFeedSpawn<'_>,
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
        spawn: &mut crate::tab::LiveFeedSpawn<'_>,
        stages: impl IntoIterator<Item = FrameStage>,
    ) {
        self.draw_frame_with_stages(ui, now, spawn, stages, FrameTailPlan::stages());
    }
}

impl QuantickApp {
    /// One frame of the application: drain, lay out the chrome, draw the
    /// chart.
    ///
    /// Everything `update` does that is not eframe's own bookkeeping, so a
    /// test can run a real frame against a headless [`egui::Context`] and read
    /// what was painted — the only honest way to assert that a chart is on
    /// screen rather than a blank rectangle.
    pub(super) fn draw_frame(&mut self, ui: &mut egui::Ui, now: Instant) {
        super::native_windows::draw(self, ui, now);
    }

    fn run_frame_stage<T: IntoIterator<Item = FrameTailStage>>(
        &mut self,
        stage: FrameStage,
        ui: &mut egui::Ui,
        now: Instant,
        scratch: &mut FrameScratch,
        spawn: &mut crate::tab::LiveFeedSpawn<'_>,
        tail: &mut Option<T>,
    ) {
        let ctx = &ui.ctx().clone();
        crate::popup::note_panel_room(ui);
        let presented = self.presentation.resolve(&self.runtime, ctx).is_ok();
        if !stage.runs(presented, self.chrome.title_bar.surface.is_home()) {
            return;
        }
        match stage {
            FrameStage::RecordFrameTime => self.health.frames.record_frame(now),
            FrameStage::DrainSources => self.drain_tabs(),
            FrameStage::ExpireHistoryNotes => self.expire_history_notes(now),
            #[cfg(any(feature = "scenario-harness", test))]
            FrameStage::HistoryNoteHook => {
                self.chrome
                    .harness
                    .apply_history_note_hook(&mut self.runtime.tabs);
            }
            #[cfg(any(feature = "control-harness", test))]
            FrameStage::EnableControlAccess => self.enable_scenario_control(ctx),
            FrameStage::ReplayTrace => {
                super::control_host::lend_gateway(self, |access, app| {
                    access.service_replay_trace(app);
                });
            }
            #[cfg(any(feature = "control-harness", test))]
            FrameStage::TakeMark => self.take_scenario_mark(),
            #[cfg(any(feature = "control-harness", test))]
            FrameStage::AnnotateHooks => super::demo_hooks::apply_control_annotate_hooks(self),
            #[cfg(any(feature = "control-harness", test))]
            FrameStage::EvidenceHook => super::demo_hooks::apply_control_evidence_hook(self, ctx),
            FrameStage::GatewayService => self.service_gateway(ctx),
            #[cfg(any(feature = "scenario-harness", feature = "drawing-harness", test))]
            FrameStage::ScenarioHooks => {
                super::demo_hooks::apply_scenario_hooks(self.workspace_calls().bound())
            }
            #[cfg(any(feature = "scenario-harness", test))]
            FrameStage::WindowStartupHook => self.chrome.window_startup.apply(ctx),
            FrameStage::WindowHousekeeping => self.window_housekeeping(now, ctx),
            FrameStage::TabKeys => self.tab_keys_stage(ctx, scratch),
            FrameStage::MarketKeys => self.handle_market_keys(ctx, now),
            FrameStage::MenuBar => self.draw_menu_bar_stage(ui),
            FrameStage::HomeToolbar => super::home_wiring::stand_in_for_toolbar(self),
            FrameStage::Toolbar => super::chrome::toolbar::draw(self, ui),
            FrameStage::IndicatorSurfaces => self.service_indicator_requests(),
            FrameStage::IndicatorDialogs => self.indicator_wiring().draw_indicator_surfaces(ctx),
            FrameStage::StrategyPopupRequests => surfaces::open_requested_strategy_popups(
                &mut self.runtime.tabs,
                &mut self.surfaces.strategy_popup,
            ),
            FrameStage::Surfaces => self.draw_surface_stage(ui, now),
            FrameStage::IndicatorMaintenance => {
                maintain_indicators(&mut self.workspace_calls(), ctx)
            }
            FrameStage::StatusLine => self.draw_status_line(ui, scratch),
            FrameStage::LayoutDialogs => self.layout_adapter().draw_layout_delete_confirm(ctx),
            FrameStage::ReplayBrowser => self.draw_replay_browser_stage(ui),
            FrameStage::DrawingRail => self.draw_drawing_rail_stage(ui),
            FrameStage::Dock => self.draw_dock_stage(ui),
            FrameStage::PinnedInspector => self.draw_pinned_inspector_stage(ui, now),
            FrameStage::LayoutSwitches => apply_layout_switches(&mut self.workspace_calls()),
            FrameStage::FeedSwitch => self.apply_feed_switch(),
            FrameStage::MirrorLoadingWaits => {
                panels::mirror_loading_waits(&self.surfaces.replay_browser, &mut self.runtime.tabs);
            }
            FrameStage::HomeCanvas => draw_home_canvas_stage(self, ui, scratch),
            FrameStage::Canvas => self.draw_canvas_stage(ui, scratch),
            FrameStage::DrawingChrome => {
                self.drawing_chrome(ctx, now, scratch.canvas.begin_text_edit)
            }
            FrameStage::StrategyCleanup => self.active_tab_mut().apply_strategy_cleanup(),
            FrameStage::Tail => {
                if let Some(tail) = tail.take() {
                    let _unsupported = self.run_frame_tail(ctx, now, &scratch.canvas, spawn, tail);
                }
            }
            FrameStage::RequestRepaint => ctx.request_repaint_after(REPAINT_INTERVAL),
            FrameStage::BackgroundStrategyCleanup => {
                super::frame_tail::clean_up_background_strategies(&mut self.runtime.tabs);
            }
            FrameStage::PlayAlerts => self.play_alerts(),
            FrameStage::BackgroundPaperPanels => super::frame_tail::settle_background_paper_panels(
                &mut self.runtime.tabs,
                &mut self.surfaces.toast,
                now,
            ),
        }
    }

    /// The chart background for the frame, then the keyboard claims: the
    /// surfaces', then the tab keys, which may enter or leave Home.
    fn tab_keys_stage(&mut self, ctx: &egui::Context, scratch: &mut FrameScratch) {
        scratch.background = Some(pane::background_color(&self.runtime.style));
        self.surfaces.capture_keyboard(ctx);
        let surface = &mut self.chrome.title_bar.surface;
        super::home_wiring::observe_market(&self.runtime.tabs, surface);
        self.handle_tab_keys(ctx);
    }

    fn draw_menu_bar_stage(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        self.draw_menu_bar(ui);
        self.surfaces.draw_slot_unscoped_with_env(
            quantick_ui_model::Slot::MenuDialogs,
            &mut ViewContext { ctx, ui: None },
            Some(&mut BorrowedSurfaceEnv::Access(AccessPanelEnv {
                access: self.control.control_access.as_mut(),
            })),
        );
    }

    fn draw_drawing_rail_stage(&mut self, ui: &mut egui::Ui) {
        panels::draw_drawing_rail(ui, &mut self.surfaces, &mut self.runtime.tabs);
        self.settle_drawing_rail();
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
        let ctx = &ui.ctx().clone();
        let palette = &self.surfaces.market_palette.model_state;
        let markets = (self.surfaces.hooks_pending() || palette.is_open())
            .then(|| std::sync::Arc::new(workspace_calls!(self).listed_markets()));
        let late = surfaces::draw_surfaces(
            ctx,
            now,
            &mut self.surfaces,
            surfaces::SurfaceOwners {
                alerts: &self.runtime.alerts,
                display_offset_minutes: self.runtime.tz.minutes(),
                indicators: &mut self.runtime.indicators,
                store: self.runtime.workspace.files.layouts(),
                alert_failure: self.audio.alert_failure.as_deref(),
                style: &self.runtime.style,
                footprint_config: &self.runtime.footprint_config,
                tabs: &mut self.runtime.tabs,
                markets: markets.as_ref(),
            },
        );
        self.apply_late_effects(late);
    }

    fn draw_status_line(&mut self, ui: &mut egui::Ui, scratch: &mut FrameScratch) {
        let ctx = &ui.ctx().clone();
        let now_ms = crate::metrics::wall_clock_ms();
        scratch.now_ms = now_ms;
        scratch.stall = self.active_tab().stall_at(&self.config, now_ms);
        let stall = scratch.stall.as_ref();
        panels::observe_connections(ctx, &mut self.runtime.tabs, &self.config, now_ms, stall);
        let open =
            self.surfaces.feed_notice.model_state.open() == Some(self.runtime.tabs.active_id());
        let tab = &self.runtime.tabs[self.runtime.tabs.active_index()];
        let lead = statusbar::StatusLead::of(tab, stall, now_ms, open);
        let model = (self.health)
            .status_model(self.runtime.bound(&self.presentation.binding), &self.config);
        scratch.status = statusbar::draw(ui, &model, self.runtime.tz, &lead);
        if scratch.status.open_display_settings {
            let display = SettingsSection::Display;
            super::menu_bar::apply_menu_command_on(self, ctx, MenuCommand::OpenSettings(display));
            ctx.request_repaint();
        }
        if scratch.status.open_trading_tab {
            self.surfaces.dock.open_tab(DockTab::Trading);
        }
    }

    fn draw_replay_browser_stage(&mut self, ui: &mut egui::Ui) {
        let (asked, tabs, config) = (&mut self.chrome.windows, &self.runtime.tabs, &self.config);
        let action = panels::draw_replay_browser(ui, &mut self.surfaces, tabs, config, asked);
        self.settle_replay_browser(action);
    }

    fn draw_dock_stage(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let rail = strategy_desk::settle(self as &mut ControlWindow, ctx);
        let response = panels::draw_dock(ui, &mut self.surfaces, &mut self.runtime, rail.as_ref());
        self.settle_dock(ui, response)
    }

    /// The chart takes whatever the panels left.
    fn draw_canvas_stage(&mut self, ui: &mut egui::Ui, scratch: &mut FrameScratch) {
        // Read before the canvas borrows the tabs, and answered after it
        // lets go.
        let popup_tab = self.runtime.tabs.active_id();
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
                };
                tab.draw_canvas(popup_tab, ui, area, &mut chrome);
                super::canvas_wiring::settle_canvas(self, ui.ctx());
                // Each visible pane published its own reserved footer during
                // the canvas split. Draw the shared catalogue into every one
                // now, while their exact same-frame rectangles are available.
                self.layout_adapter().draw_layout_strips(ui);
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
            });
        scratch.canvas = answers;
    }

    fn run_frame_tail(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        answers: &canvas::CanvasAnswers,
        spawn: &mut crate::tab::LiveFeedSpawn<'_>,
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
        self.settle_tail(tail)
    }
}

#[cfg(test)]
impl QuantickApp {
    /// The status line's model, as the status stage reads it.
    pub(super) fn status_model(&self) -> crate::statusbar::StatusModel {
        (self.health).status_model(self.runtime.bound(&self.presentation.binding), &self.config)
    }

    /// The health line, as the housekeeping stage emits it.
    pub(super) fn maybe_emit_summary(&mut self, now: Instant, ctx: &egui::Context) {
        self.emit_summary(now, ctx);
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
        spawn: &mut crate::tab::LiveFeedSpawn<'_>,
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
        spawn: &mut crate::tab::LiveFeedSpawn<'_>,
        stages: impl IntoIterator<Item = FrameStage>,
        tail: T,
    ) {
        let ctx = &ui.ctx().clone();
        self.presentation.context = Some(ctx.clone());
        sync_appearance(Some(ctx), &mut self.runtime, &mut self.drawings.presets);
        let mut scratch = FrameScratch::default();
        let mut tail = Some(tail);
        for stage in stages {
            self.run_frame_stage(stage, ui, now, &mut scratch, spawn, &mut tail);
        }
    }
}

/// Publish already-validated per-owner defaults before any frame operation creates or paints objects.
pub(super) fn sync_appearance(
    ctx: Option<&egui::Context>,
    runtime: &mut super::workspace_runtime::WorkspaceRuntime,
    presets: &mut quantick_drawings::presets::PresetStore,
) {
    if let Some(ctx) = ctx {
        crate::theme::sync(ctx, &runtime.appearance);
    }
    presets.sync_theme(&runtime.appearance);
    if runtime
        .chart_theme
        .sync(&mut runtime.style, &runtime.appearance)
    {
        runtime.style_revision = runtime.style_revision.saturating_add(1);
    }
    // After the window style: marks resolve on the canvas this frame paints.
    let theme = runtime.appearance.resolved();
    for pane in runtime.tabs.iter_mut().flat_map(|tab| tab.panes_mut()) {
        let (surface, candles) = (pane.surface(), &mut pane.presentation.candles);
        candles.follow_theme(theme, surface);
        let canvas = candles.canvas(&runtime.style, theme, surface);
        pane.drawings.follow_ground(&*presets, canvas);
    }
}
