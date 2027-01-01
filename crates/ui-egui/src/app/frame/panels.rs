//! The edge panels a frame reserves around the chart, each drawn against the
//! owners it reads and nothing else: the replay browser, the drawing rail and
//! the right dock, and the waits the loading overlay mirrors from them.
//!
//! Each function answers what the panel asked for; the frame applies it.

use eframe::egui;
use quantick_workspace::arrangement::strip::StripSurface;

use crate::app::arrangement_host::ArrangementHost;
use crate::loading::LoadingTask;
use crate::replay_view::ReplayAction;
use crate::shell::Tab;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::surfaces::replay_browser::{ReplayBrowser, ReplayBrowserExt as _};
use crate::surfaces::{BorrowedSurfaceEnv, DockFacts, PaperPanelEnv, SurfaceResponse};
use crate::surfaces::{Surfaces, ViewContext};
use quantick_shell_runtime::frame_upkeep;
use quantick_stores::config::AppConfig;
use quantick_ui_model::replay_browser::{Effects, Intent as Replay};
use quantick_ui_model::tool_rail::{Facts, Intent};

/// The replay page's requests and, while the *active* tab plays a session, its
/// transport bar. A background tab's recording keeps advancing on its own
/// feed thread; what it does not get is the strip, which speaks for one tab
/// at a time (§11). Opens first on what the windows asked of it.
pub(super) fn draw_replay_browser(
    ui: &mut egui::Ui,
    surfaces: &mut Surfaces,
    tabs: &ArrangementHost,
    config: &AppConfig,
    asked: &mut std::collections::BTreeSet<&'static str>,
    chart: Option<u64>,
    surface: &mut StripSurface,
) -> (Option<ReplayAction>, Effects) {
    let ctx = &ui.ctx().clone();
    for intent in quantick_ui_model::replay_browser::asked(asked) {
        surfaces.replay_browser.dispatch(intent);
    }
    if surfaces.replay_browser.model_state.browser_open {
        // The drawer is drawn beside a market only.
        surface.show_market();
        surfaces
            .dock
            .open_tab(quantick_workspace::dock::DockTab::Session);
        surfaces.replay_browser.dispatch(Replay::SetOpen(false));
    }
    let tab = &tabs[tabs.active_index()];
    // The instruments the download tab offers with one click. A dated
    // contract rolls every couple of months, and typing `WINV26` from
    // memory is not a thing a trader should have to get right to see
    // what they can replay.
    //
    // Filtered by what the download source actually serves, which the
    // source itself answers: offering a crypto pair to a MetaTrader
    // exporter would be a click that can only end in a refusal, and
    // the chart behind this window is often on another venue entirely.
    let serves = surfaces.replay_browser.download_provider();
    let symbols = |served: bool| {
        config
            .feeds
            .iter()
            .filter(|feed| (feed.provider == serves) == served)
            .flat_map(|feed| feed.symbols.iter().map(String::as_str))
            .collect::<Vec<_>>()
    };
    let catalogue = symbols(true);
    let mut unserved = symbols(false);
    unserved.retain(|symbol| !catalogue.contains(symbol));
    let market = crate::replay_view::MarketMenu {
        current: Some(tab.core.symbol.as_str()),
        catalogue,
        unserved,
        chart,
    };
    surfaces
        .replay_browser
        .bind_pass(tab.link.replay.as_ref(), &market);
    if let Some(id) = chart {
        let held = if !tab.paper.is_flat() {
            Some("a position or order is open")
        } else {
            let armed = tab.core.market.strategies.any_watching();
            armed.then_some("a strategy is armed")
        };
        let replay = tab.link.replay.as_ref();
        surfaces.replay_browser.model_state.observe_stand(
            id,
            (&tab.core.feed_id, &tab.core.symbol),
            replay.map(|link| link.session.path.as_path()),
            held,
        );
    }
    let response = surfaces.draw_slot_unscoped(
        quantick_ui_model::Slot::EarlyEdgePanels,
        &mut ViewContext { ctx, ui: Some(ui) },
    );
    crate::surfaces::replay_browser::take_action(&mut surfaces.replay_browser, response)
}

/// The drawing rail, listing and managing the focused pane's objects: what
/// a click on the canvas would act on. What it asked for goes back to
/// `settle_drawing_rail`.
pub(super) fn draw_drawing_rail(
    ui: &mut egui::Ui,
    surfaces: &mut Surfaces,
    tabs: &mut ArrangementHost,
) -> SurfaceResponse {
    let ctx = &ui.ctx().clone();
    let side = tabs[tabs.active_index()].focused_side();
    let tab = tabs.runtime_mut(tabs.active_index());
    let drawings = &mut tab.pane_mut(side).drawings;
    surfaces.toolrail.update(Intent::Observe(Facts {
        count: drawings.shown_count(),
        draft: drawings.draft().is_some(),
        draft_len: drawings.draft_len(),
        all_hidden: drawings.all_hidden(),
        all_locked: drawings.all_locked(),
        manager_open: surfaces.drawing_chrome.manager_open(),
    }));
    surfaces.draw_slot_unscoped(
        quantick_ui_model::Slot::EdgePanels,
        &mut ViewContext { ctx, ui: Some(ui) },
    )
}

/// The right dock. The Trading tab speaks for the market on screen: one tab,
/// one simulator, and the dock reads the active tab's — exactly like the tape
/// and the session panel beside it.
pub(super) fn draw_dock(
    ui: &mut egui::Ui,
    surfaces: &mut Surfaces,
    runtime: &mut crate::app::workspace_runtime::WorkspaceRuntime,
    (strategies, plugins): (
        Option<&crate::strategy_desk::Rail>,
        Option<&quantick_shell_runtime::plugin_panel::Shown>,
    ),
) -> SurfaceResponse {
    let ctx = &ui.ctx().clone();
    let kill = runtime.kill_notice();
    let (tabs, route) = (&mut runtime.tabs, runtime.broker.sheet());
    quantick_shell_runtime::paper_account::follow_journals(tabs);
    let live = if surfaces.dock.model_state.tab() == Some(quantick_workspace::dock::DockTab::Trades)
    {
        quantick_shell_runtime::paper_account::journal_scope(tabs).live
    } else {
        Vec::new()
    };
    let Tab { link, paper, .. } = tabs.runtime_mut(tabs.active_index());
    // The dock and the page it draws are two fields of one registry.
    let Surfaces {
        dock,
        replay_browser,
        alerts,
        ..
    } = surfaces;
    let mut replay_page = |ui: &mut egui::Ui| replay_browser.page(ui);
    let mut env = BorrowedSurfaceEnv::Paper(PaperPanelEnv {
        replay: link.replay.as_ref(),
        paper,
        timezone: runtime.tz,
        facts: DockFacts {
            live_journals: &live,
            alerts_open: alerts.is_open(),
            route,
            kill: kill.as_ref(),
            strategies,
            plugins,
            replay_page: Some(&mut replay_page),
        },
    });
    crate::surfaces::dock::draw_dock(dock, &mut ViewContext { ctx, ui: Some(ui) }, &mut env)
}

const OFF_TAPE: &str = "This trade is outside the bars on the flow chart - nothing to centre on.";

/// The ledger's jump-to-trade: center the flow pane on the round trip's
/// midpoint, the object manager's own "select and centre".
///
/// The covering lookup, the same one the marks are painted through: a trade
/// the flow chart's bars do not reach has nowhere to be centred on, and
/// scrolling to the clamped edge instead would land the trader on a bar
/// holding no mark and no explanation. Saying so is the whole of the handling
/// — the row stays in the ledger.
///
/// The message names the flow chart rather than "the chart": in a split tab
/// the time pane keeps its own, longer window, so the same round trip can be
/// off this one and painted on that one. A quiet ask (a picked row) leaves it to the corner.
pub(in crate::app) fn center_flow_on_trade(tab: &mut Tab, opened: i64, closed: i64, loud: bool) {
    let covered = tab
        .flow_pane
        .covering_slot_at_time(opened)
        .zip(tab.flow_pane.covering_slot_at_time(closed));
    match covered {
        Some((entry, exit)) => {
            let pane = &mut tab.flow_pane;
            if let Some(area) = pane.frame.chart_area {
                let slots = pane.slots();
                let mid = (entry + exit) as f32 / 2.0;
                pane.model.viewport.center_on_bar(mid, area.width(), slots);
            }
        }
        None => {
            // Said as an event as well as on screen: an operator driving the
            // ledger without eyes on the toast must be able to tell a refusal
            // from a silent no-op.
            tracing::info!(
                target: "quantick::app",
                event_code = "TRADE_NAVIGATE_OFF_TAPE",
                opened_ms = opened,
                closed_ms = closed,
                "jump-to-trade refused: the flow chart has no bar for the fills"
            );
            if loud {
                tab.paper.show_toast(OFF_TAPE.to_owned());
            }
        }
    }
}

/// Tell the connection states what this frame found: the active tab's on the
/// stall already taken for it, the background ones on a slower beat, because the
/// control plane reads them all and nobody is looking at them.
pub(super) fn observe_connections(
    ctx: &egui::Context,
    tabs: &mut ArrangementHost,
    config: &quantick_stores::config::AppConfig,
    now_ms: i64,
    active_stall: Option<&quantick_sources::recovery::Stall>,
) {
    #[cfg(feature = "harness")]
    if crate::loading::reconnect_press_due(now_ms) {
        let _ = tabs.runtime_mut(tabs.active_index()).reconnect_feed(config);
    }
    frame_upkeep::reconnect_dead_plugins(tabs, config, now_ms);
    let active = tabs.active_index();
    let tab = tabs.runtime_mut(active);
    tab.observe_connection(config, now_ms, active_stall);
    super::canvas::settle_overlay_control(ctx, tab, config, now_ms);
    frame_upkeep::observe_connections(tabs, config, now_ms, |index| index != active);
}

/// Waits owned by other components, mirrored level-style each frame so the
/// overlay needs no push notifications from either.
pub(super) fn mirror_loading_waits(replay_view: &ReplayBrowser, tabs: &mut ArrangementHost) {
    let replay_loading = replay_view.is_loading();
    let tab = tabs.runtime_mut(tabs.active_index());
    let book_syncing = tab.tape().is_syncing();
    tab.loading
        .set_active(LoadingTask::ReplaySession, replay_loading);
    tab.loading.set_active(LoadingTask::BookSync, book_syncing);
}

/// Paint the full borrowed drawing pass before resolving its host effects.
pub(super) fn draw_pinned_inspector(
    ui: &mut egui::Ui,
    drawings: &crate::app::drawing_controller::DrawingController,
    surfaces: &mut Surfaces,
    tabs: &ArrangementHost,
) -> crate::surfaces::drawing_chrome::DrawingChromeAsk {
    let ctx = &ui.ctx().clone();
    use crate::app::drawing_controller::DrawingReadAccess;
    let response = {
        let host = DrawingReadAccess::new(tabs);
        let env = drawings.pinned_env(
            ctx,
            &host,
            &surfaces.toolrail,
            surfaces.drawing_chrome.inspector_pinned(),
        );
        let mut borrowed = crate::surfaces::BorrowedSurfaceEnv::Drawings(&env);
        surfaces.draw_slot_unscoped_with_env(
            quantick_ui_model::Slot::PinnedInspector,
            &mut crate::surfaces::ViewContext { ctx, ui: Some(ui) },
            Some(&mut borrowed),
        )
    };
    let mut ask = crate::surfaces::drawing_chrome::DrawingChromeAsk::default();
    for effect in response.model_effects {
        if let quantick_ui_model::HostEffect::DrawingChrome(effect) = effect {
            ask.merge(effect);
        }
    }
    ask
}
