//! The egui application: drains the live feed, renders bars, surfaces metrics,
//! and lets the user switch bar type live.
//!
//! Coordinate math lives in [`crate::chart`] (pure, tested), trade → bar logic
//! and the bar-type dispatch in [`crate::state`] (pure, tested), and the frame
//! threshold and wall clock in [`quantick_shell_runtime::metrics`]. This layer
//! owns the tracing and the widgets, drains the feed each frame, and turns
//! everything into egui shapes.
//!
//! What is on the canvas lives one layer down, in [`crate::pane`]: the bar
//! series, the viewport, the drawings and the indicator slots belong to a
//! [`ChartPane`], not to the window. The market feeding that pane — channels,
//! connection state, notices, history counters — is still owned here.

#[cfg(any(feature = "drawing-harness", feature = "quick-range-harness", test))]
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use quantick_shell_runtime::metrics::instant_now;
#[cfg(test)]
use std::time::Instant;

use eframe::egui;

use crate::canvas_layout::PaneIdAllocator;

pub(crate) mod alerts_runtime;
mod arrangement_adapter;
mod canvas_owner;
pub(crate) mod canvas_wiring;
mod workspace_calls;
mod workspace_runtime;
use quantick_shell_runtime::workspace_runtime::FIRST_TAB_ID;
#[cfg(test)]
use quantick_workspace::workspace_commit::DeskWrite;
pub(crate) mod arrangement_host;
use arrangement_host::ArrangementHost;
mod chart_settings_wiring;
pub(crate) mod chrome;
pub(crate) mod control_host;
pub(crate) use control_host::{ChromePort, ControlWindow, GatewayPort, TabsPort};
pub(crate) mod deal_recording_wiring;
mod demo_hooks;
pub(crate) mod drawing_controller;
mod drawing_magnet;
pub(crate) mod screenshot;

mod frame;
mod frame_calls;
pub(crate) use drawing_controller::resolve_drawing_response;
use frame_calls::FrameCalls;
mod frame_tail;
mod window_health;
use quantick_shell_runtime::health;
mod home_wiring;
mod indicator_manager;
mod indicator_owner;
mod indicator_wiring;
pub(crate) mod launch_hooks;
mod layout_wiring;
mod live_desk;
mod menu_bar;
pub(crate) mod native_windows;
pub(crate) mod paper_wiring;
mod replay_and_history;
mod script_editor_wiring;
mod strategy_describe_wiring;
pub(crate) mod title_bar;

fn saved_context_intervals(bars: &[String], time_bars: Option<&str>) -> Vec<i64> {
    let default = crate::time_header::DEFAULT_INTERVAL_MS;
    quantick_stores::ui_state::saved_context_intervals(bars, time_bars, default)
}

use crate::shell::Tab;
use crate::surfaces::replay_browser::ReplayBrowserExt as _;
use quantick_feed::FeedHandle;
use quantick_stores::config::AppConfig;
use quantick_stores::symbols_file::{self, AddedSymbols};
use quantick_stores::ui_state::{self, set_aside_notices};
#[cfg(any(feature = "scenario-harness", test))]
use replay_and_history::context_menu_point;

use quantick_stores::bubble_asset_store::open_asset_bubbles;

use crate::pane::ChartPane;

/// The quantick chart window.
///
/// One workspace: N open markets ([`Tab`]) and the chrome around them. The
/// chrome is what is single-instance by nature — one menu bar, one toolbox,
/// one dock, one appearance, one status line — plus the indicator persistence
/// layer, which describes a workspace rather than a market.
pub struct QuantickApp {
    /// One process-owned workspace; a window binding never owns its sessions.
    runtime: workspace_runtime::WorkspaceRuntime,
    presentation: workspace_runtime::WindowPresentation,
    chrome: chrome::ChromeState,
    /// Allocated process-wide, independent of presentation placement.
    pane_ids: PaneIdAllocator,
    added_symbols: AddedSymbols,
    config: AppConfig,
    control: control_host::ControlState,
    surfaces: crate::surfaces::Surfaces,
    drawings: drawing_controller::DrawingController,
    audio: replay_and_history::AlertState,
    health: health::HealthCounters,
}

/// Constructor-only inputs, consumed at the owners' existing launch phases.
/// This value is never retained on the app or used as a frame context.
#[derive(Default)]
pub(crate) struct AppLaunch {
    pub describe: quantick_shell_runtime::strategy_describe::Worker,
    pub control_access: Option<control_host::ControlAccess>,
    #[cfg(any(feature = "scenario-harness", test))]
    pub scenario: quantick_feed::hooks::CapturedInputs,
    #[cfg(any(feature = "control-harness", test))]
    pub control: control_host::ControlLaunch,
    #[cfg(any(feature = "scenario-harness", test))]
    pub window: crate::launch::window::WindowStartupState,
    #[cfg(any(feature = "drawing-harness", test))]
    pub toolrail: quantick_ui_model::tool_rail::launch_env::RailLaunch,
    #[cfg(any(feature = "quick-range-harness", test))]
    pub quick_range: crate::surfaces::drawing_chrome::QuickRangeLaunch,
    #[cfg(any(feature = "drawing-harness", test))]
    pub drawing_chrome:
        quantick_ui_model::drawing_chrome::scenario::launch_env::DrawingChromeLaunch,
}

fn layout_adapter_with<'a>(
    runtime: &'a mut workspace_runtime::WorkspaceRuntime,
    chrome: layout_wiring::LayoutLender<'a>,
) -> layout_wiring::LayoutAdapter<'a> {
    let (store, book) = runtime.workspace.files.layouts_with_book();
    layout_wiring::LayoutAdapter {
        active: runtime.tabs.active_index(),
        tabs: &mut runtime.tabs,
        indicators: &mut runtime.indicators,
        store,
        book,
        chrome,
    }
}

fn layout_adapter<'a>(
    runtime: &'a mut workspace_runtime::WorkspaceRuntime,
    surfaces: &'a mut crate::surfaces::Surfaces,
) -> layout_wiring::LayoutAdapter<'a> {
    let chrome = layout_wiring::LayoutLender {
        drawing_chrome: &mut surfaces.drawing_chrome,
        toast: &mut surfaces.toast,
        dialogs: &mut surfaces.layout_dialogs,
        indicator_settings: &mut surfaces.indicator_settings,
    };
    layout_adapter_with(runtime, chrome)
}

impl<'a> workspace_calls::WorkspaceCalls<'a> {
    pub(super) fn reborrow(&mut self) -> workspace_calls::WorkspaceCalls<'_> {
        workspace_calls::WorkspaceCalls {
            runtime: self.runtime,
            presentation: self.presentation,
            chrome: self.chrome,
            pane_ids: self.pane_ids,
            config: self.config,
            added_symbols: self.added_symbols,
            control: self.control,
            surfaces: self.surfaces,
            health: self.health,
            drawings: self.drawings,
            audio: self.audio,
        }
    }

    pub(super) fn into_bundle_adapter(self) -> arrangement_adapter::WorkspaceBundleAdapter<'a> {
        let runtime = self.runtime.bound_mut(&self.presentation.binding);
        let chrome = arrangement_adapter::ArrangementLender {
            layout: layout_wiring::LayoutLender {
                drawing_chrome: &mut self.surfaces.drawing_chrome,
                toast: &mut self.surfaces.toast,
                dialogs: &mut self.surfaces.layout_dialogs,
                indicator_settings: &mut self.surfaces.indicator_settings,
            },
            toolrail: &mut self.surfaces.toolrail,
            dock: &mut self.surfaces.dock,
            palette: &mut self.surfaces.market_palette,
            window_menu: &mut self.chrome.window_menu,
            settings: &mut self.surfaces.settings_window,
            context: self.presentation.context.as_ref(),
            #[cfg(any(feature = "scenario-harness", test))]
            harness: &self.chrome.harness,
        };
        let arrangement = arrangement_adapter::ArrangementAdapter {
            tabs: &mut runtime.tabs,
            config: self.config,
            style: &mut runtime.style,
            pane_ids: self.pane_ids,
            workspace: &mut runtime.workspace,
            indicators: &mut runtime.indicators,
            tz: &mut runtime.tz,
            show_perf: &mut self.health.show_perf,
            record_deals: &mut self.chrome.record_deals,
            history: &mut runtime.history,
            surface: &mut self.chrome.title_bar.surface,
            chrome,
        };
        arrangement_adapter::WorkspaceBundleAdapter {
            arrangement,
            alerts: &mut runtime.alerts.core,
            replay: &self.surfaces.replay_browser.model_state,
            added_symbols: self.added_symbols,
            drawing_presets: &mut self.drawings.presets,
            footprint_config: &mut runtime.footprint_config,
            chart_settings: &mut self.surfaces.chart_settings.model_state,
            home: crate::store_home::COCKPIT_HOME,
            spawn: arrangement_adapter::spawn_feed,
            layers: crate::pane::registered_layers,
        }
    }

    pub(super) fn bundle_adapter(&mut self) -> arrangement_adapter::WorkspaceBundleAdapter<'_> {
        self.reborrow().into_bundle_adapter()
    }

    pub(super) fn into_layout(self) -> layout_wiring::LayoutAdapter<'a> {
        let runtime = self.runtime.bound_mut(&self.presentation.binding);
        layout_adapter(runtime, self.surfaces)
    }

    pub(super) fn arrangement_adapter(&mut self) -> arrangement_adapter::ArrangementAdapter<'_> {
        self.reborrow().into_bundle_adapter().arrangement
    }

    /// The owners that paint nothing, over the same workspace, bound.
    pub(crate) fn owners(self) -> workspace_calls::WorkspaceOwners<'a> {
        workspace_calls::WorkspaceOwners {
            runtime: self.runtime.bound_mut(&self.presentation.binding),
            config: self.config,
            presets: &mut self.drawings.presets,
            layers: crate::pane::registered_layers,
            pane_ids: self.pane_ids,
            show_perf: &mut self.health.show_perf,
            record_deals: &mut self.chrome.record_deals,
            strip: &mut self.chrome.title_bar.surface,
            replay: &self.surfaces.replay_browser.model_state,
            chart_settings: &mut self.surfaces.chart_settings.model_state,
            chrome: arrangement_adapter::ArrangementLender {
                layout: layout_wiring::LayoutLender {
                    drawing_chrome: &mut self.surfaces.drawing_chrome,
                    toast: &mut self.surfaces.toast,
                    dialogs: &mut self.surfaces.layout_dialogs,
                    indicator_settings: &mut self.surfaces.indicator_settings,
                },
                toolrail: &mut self.surfaces.toolrail,
                dock: &mut self.surfaces.dock,
                palette: &mut self.surfaces.market_palette,
                window_menu: &mut self.chrome.window_menu,
                settings: &mut self.surfaces.settings_window,
                context: self.presentation.context.as_ref(),
                #[cfg(any(feature = "scenario-harness", test))]
                harness: &self.chrome.harness,
            },
        }
    }

    /// The same owners reborrowed, for a call that keeps the lent calls.
    pub(crate) fn owners_mut(&mut self) -> workspace_calls::WorkspaceOwners<'_> {
        self.reborrow().owners()
    }
}

impl GatewayPort for QuantickApp {
    fn gateway_slot(&mut self) -> &mut Option<control_host::ControlAccess> {
        &mut self.control.control_access
    }
    fn as_window(&mut self) -> &mut ControlWindow {
        self
    }
    fn workspace(&self) -> &workspace_runtime::WorkspaceRuntime {
        self.runtime.bound(&self.presentation.binding)
    }
    fn workspace_calls(&mut self) -> workspace_calls::WorkspaceCalls<'_> {
        workspace_calls::WorkspaceCalls {
            runtime: &mut self.runtime,
            presentation: &self.presentation,
            chrome: &mut self.chrome,
            pane_ids: &mut self.pane_ids,
            config: &mut self.config,
            added_symbols: &mut self.added_symbols,
            control: &mut self.control,
            surfaces: &mut self.surfaces,
            health: &mut self.health,
            drawings: &mut self.drawings,
            audio: &mut self.audio,
        }
    }
    #[cfg(any(feature = "scenario-harness", test))]
    fn workspace_file(&mut self) -> arrangement_adapter::WorkspaceBundleAdapter<'_> {
        self.workspace_bundle_adapter()
    }
}

impl QuantickApp {
    /// The active tab beside the config it reads.
    ///
    /// Split here, once, because almost every tab operation needs both and
    /// `self.runtime.tabs[i].f(&self.config)` is a borrow error at every call site.
    pub(super) fn active_with_config(&mut self) -> (&mut Tab, &AppConfig) {
        (self.runtime.active_tab_mut(), &self.config)
    }

    /// The tab on screen.
    pub(super) fn active_tab(&self) -> &Tab {
        self.runtime.bound(&self.presentation.binding).active_tab()
    }

    /// See [`Self::active_tab`].
    pub(super) fn active_tab_mut(&mut self) -> &mut Tab {
        self.runtime
            .bound_mut(&self.presentation.binding)
            .active_tab_mut()
    }

    /// The pane the chrome speaks for: the active tab's focused pane (§11).
    #[cfg(any(feature = "scenario-harness", test))]
    pub(super) fn focused_pane(&self) -> &ChartPane {
        self.active_tab().focused_pane()
    }

    pub(super) fn focused_pane_mut(&mut self) -> &mut ChartPane {
        self.active_tab_mut().focused_pane_mut()
    }

    /// The pane every drawing surface speaks for: the one holding the
    /// selection, which is the focused pane unless a shared mark was taken
    /// from the chart it is mirrored on (see [`Tab::drawing_side`]).
    ///
    /// The inspector, the keyboard, the object manager and the toast all read
    /// through here, so an object selected on either of its two charts is
    /// edited and deleted from either of them.
    #[cfg(test)]
    pub(super) fn drawing_pane_mut(&mut self) -> &mut ChartPane {
        self.active_tab_mut().drawing_pane_mut()
    }

    /// The same, restoring `workspace` over the configured defaults.
    ///
    /// The first tab is already streaming when this is called — `main` spawns
    /// it, because a window with no feed has nothing to show while it waits —
    /// so the caller is expected to have picked its market from
    /// [`Workspace::first_market`]. Everything else the workspace remembers is
    /// applied here.
    ///
    /// `workspace` must already have been through
    /// [`Workspace::restore`](ui_state::Workspace::restore): this function
    /// opens what it is given, and a market the config no longer offers is not
    /// its to discover.
    #[must_use]
    pub fn new_with_workspace(
        config: AppConfig,
        feed_id: impl Into<String>,
        symbol: impl Into<String>,
        spec: impl Into<crate::state::BarConfiguration>,
        feed: FeedHandle,
        workspace: ui_state::Workspace,
        mut launch: AppLaunch,
    ) -> Self {
        let state_path = crate::store_home::path(quantick_paper::state::STATE_FILE);
        // Read before `config` is moved into the struct below: this seeds the
        // window's own copy of the span, which the trader then edits.
        let reach_span_minutes = config.history.reach_span_minutes;
        let paper_state = crate::paper_state::load(&state_path);
        let (trades_dir, consolidated) = crate::store_home::journal_home(
            config.paper.trades_dir.as_deref(),
            paper_state.trades_dir.as_deref(),
            &state_path,
        );
        let mut pane_ids = PaneIdAllocator::new();
        let mut tab = Tab::new(
            pane_ids.alloc(),
            feed_id.into(),
            symbol.into(),
            spec,
            feed,
            trades_dir.clone(),
            quantick_shell_runtime::metrics::now(instant_now()),
        );
        // The ticket settings the trader left, unless a launch hook outranks them.
        tab.paper.restore_settings(&paper_state);
        crate::paper_state::restore_money(tab.paper.account_mut(), &paper_state);
        let mut runtime = workspace_runtime::open(tab, trades_dir, reach_span_minutes, &config);
        let added_symbols = symbols_file::load(runtime.workspace.files.symbols_path());
        let presentation = workspace_runtime::WindowPresentation::first(&mut runtime);
        let mut app = Self {
            runtime,
            presentation,
            chrome: chrome::ChromeState::new(&mut launch),
            pane_ids,
            added_symbols,
            config,
            control: control_host::ControlState {
                control_access: launch.control_access,
                #[cfg(any(feature = "control-harness", test))]
                scenarios: Default::default(),
            },
            surfaces: crate::surfaces::Surfaces::with_describe_provider(launch.describe),
            drawings: drawing_controller::DrawingController::new(),
            audio: replay_and_history::AlertState {
                alerts: Box::new(quantick_shell_runtime::audio::Speaker::default()),
                alert_failure: None,
            },
            health: Default::default(),
        };
        app.surfaces.replay_browser.initialize(
            workspace.replay_folder.as_deref(),
            workspace.replay_day_before,
        );
        crate::surfaces::feed_notice::initialize(&mut app.surfaces.feed_notice, FIRST_TAB_ID);
        // Recording is not a display choice: it starts with the feed, so
        // hiding the map later never leaves a hole in what was captured.
        let config = app.config.clone();
        app.active_tab_mut().core.refresh_chip_label(&config);
        app.active_tab_mut().ensure_book_capture(&config);
        let assets = open_asset_bubbles(app.runtime.workspace.files.bubble_assets(), &config);
        app.active_tab_mut().bind_asset_bubbles(&config, &assets);
        // A feed read by timeframe can open straight on the timeframe chart.
        app.active_tab_mut().apply_feed_declared_layout(&config);
        // The code's own baseline, and nothing more: what a launch actually
        // opens with is `config/chart-layers.toml`, applied by
        // `LayerWiring::restore` immediately below and shipping the map on.
        // This line is what remains if that config is ever unreadable — a
        // layer nobody requested costing no projection. Capture is already
        // running either way, so it is a display choice and nothing else.
        (app.active_tab_mut().tape_mut()).edit_config(|config| config.show_depth = false);
        // What the user last had on the canvas, applied over those defaults and
        // under the autostart hooks below: an env var is an explicit request
        // for this run and must still win (see `LayerWiring::restore`).
        app.layers().restore(&crate::pane::registered_layers());
        // And the workspace itself — the tab strip, each tab's canvas, and the
        // chrome around them. After the config defaults (a saved cockpit is
        // the user's own answer to what a feed declares) and before the
        // autostart hooks, which are explicit requests for this one run.
        (app.arrangement_adapter()).restore_workspace(workspace, arrangement_adapter::spawn_feed);
        // Install staged drawing inputs before applying the remaining legacy
        // hooks and the captured rail inputs. `launch_hooks` owns their
        // construction-phase order after workspace restoration.
        #[cfg(any(feature = "quick-range-harness", test))]
        app.surfaces
            .drawing_chrome
            .quick_range()
            .queue_launch(launch.quick_range);
        #[cfg(any(feature = "drawing-harness", test))]
        app.surfaces
            .drawing_chrome
            .queue_launch(launch.drawing_chrome);
        launch_hooks::apply_launch_phase(
            &mut app,
            #[cfg(any(feature = "scenario-harness", test))]
            &launch.scenario,
            #[cfg(any(feature = "control-harness", test))]
            launch.control,
            #[cfg(any(feature = "drawing-harness", test))]
            launch.toolrail,
        );
        if let Some(notice) = crate::store_home::rescue_notice() {
            app.runtime.tabs.runtime_mut(0).paper.show_toast(notice);
        }
        if let Some(notice) = set_aside_notices() {
            crate::surfaces::toast::note(&mut app.surfaces.toast, notice, instant_now());
        }
        if let Some(summary) = consolidated
            && summary.imported() > 0
        {
            // A silent rescue would look like the app moved files on its
            // own; the toast says what happened and that copies were made.
            let toast = quantick_paper::home::import_toast(&summary);
            app.runtime.tabs.runtime_mut(0).paper.show_toast(toast);
        }
        app
    }

    /// Hand the app the window it is drawing into.
    ///
    /// Called once from `main`, which is where eframe offers the handle: the
    /// hook that needs it (`raw_input_hook`) is given only the input. One
    /// registration line rather than a constructor argument, because every
    /// other construction path — every test — wants the `None` this defaults
    /// to, which is also what every non-Windows target gets.
    pub fn attach_surface(&mut self, handle: &impl quantick_platform::HasWindowHandle) {
        self.chrome.surface = quantick_platform::ClientProbe::new(handle);
        self.presentation.native.pump.attach(handle);
    }
}

impl eframe::App for QuantickApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if let Some(cpu) = frame.info().cpu_usage {
            self.health.cpu_frames.record(cpu * 1000.0);
        }
        self.draw_frame(ui, instant_now());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.presentation.native.pump.set_active(false);
        if !self.runtime.lifetime.begin_shutdown() {
            return;
        }
        // Whatever the debounce was still holding: a level drawn a moment
        // before closing is a level the trader expects back.
        self.layout_adapter().flush_layouts();
        let _ = self.runtime.alerts.core.flush();
        if let Some(access) = self.control.control_access.as_mut() {
            access.shutdown_for_exit();
        }
    }

    /// The one place a scripted run can put a pointer event into the app.
    ///
    /// A context menu opens on a real right-click and on nothing else — there
    /// is no "open the menu" call to reach for, and reaching into egui's menu
    /// state to fake one would be a second activation path that drifts from
    /// the first. So the hook supplies the click itself, on the pane it names,
    /// and every line after that is the code a trader's own click runs.
    #[cfg(any(feature = "scenario-harness", test))]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let chart_layers = self.active_tab().flow_pane.chart_layers_menu_center();
        if self
            .chrome
            .harness
            .push_context_menu_followup(raw_input, chart_layers)
        {
            return;
        }
        // The menu bar's own button, clicked. A menu is a popup egui owns, so
        // there is no state to set that would not be a second way of opening
        // it; the hook supplies the press, and every line after it is what a
        // trader's click runs. The rect is published by the draw, so the
        // first frame has none — wait for it rather than guess.
        if title_bar::push_scripted_menu(self, ctx, raw_input) {
            return;
        }
        // The parked pointer, re-delivered — before the menu branch and not
        // inside its `else`, because a menu whose position never resolves
        // returns early for ever. `QUANTICK_CONTEXT_MENU=tape` on a canvas
        // with no lane is exactly that, and it used to take the pointer hook
        // down with it: the capture showed no compass, no crosshair and no
        // hover readout at all, and read as "the compass does not draw"
        // rather than "the menu never opened".
        let harness = &mut self.chrome.harness;
        harness.push_scripted_input(&mut self.runtime.tabs, raw_input);
        let Some(pane) = self.chrome.harness.context_menu() else {
            return;
        };
        // The divider is published by the draw, so the first frame has none:
        // wait for it rather than guess where the tape is.
        let Some(position) = context_menu_point(pane, &self.active_tab().flow_pane) else {
            return;
        };
        self.chrome.harness.context_menu_pressed(position);
        raw_input.events.push(egui::Event::PointerMoved(position));
        raw_input.events.push(egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        });
    }
}

#[cfg(test)]
mod tests;
