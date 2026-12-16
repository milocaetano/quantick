//! Native shell adapter for the workspace's headless alert owner.
use super::workspace_calls::WorkspaceCalls;
use quantick_alerts::{AlertError, DurableDrawingRef};
use quantick_control_handlers::wire::alerts::{DrawingSelector, TargetResolveError};
use quantick_session::pane_alerts::{Facts, Observer};
use quantick_shell_runtime::metrics::wall_clock_ms;
use quantick_stores::alerts::{Observation, Source};
use quantick_ui_model::alerts::requests;

/// Only native clock state lives here. The workspace book/store stay headless.
pub(crate) struct Runtime {
    pub core: quantick_stores::alerts::AlertRuntime,
    pub clock_origin: std::time::Instant,
    pub(crate) cache: quantick_stores::alerts::Cache,
}

impl Runtime {
    pub(super) fn new(path: std::path::PathBuf, utc_ms: i64) -> Self {
        Self {
            core: quantick_stores::alerts::AlertRuntime::open(path, utc_ms),
            clock_origin: std::time::Instant::now(),
            cache: quantick_stores::alerts::Cache::default(),
        }
    }

    /// Bound the source census so closed tabs cannot remain active forever.
    pub(super) fn begin_frame(&mut self) {
        self.cache.begin();
    }

    /// Reserved source-absence and idle-expiry tick, even when no prints arrive.
    pub(super) fn end_frame(&mut self) {
        self.cache.end(
            &mut self.core,
            wall_clock_ms(),
            self.clock_origin.elapsed().as_millis() as u64,
        );
    }
}

impl Observer for Runtime {
    fn reset(&mut self, reason: quantick_alerts::ResetReason) {
        self.cache.reset(&mut self.core, reason);
    }
    fn source(&mut self, source: Source<'_>) {
        self.cache.source(source);
    }
    fn pane(&mut self, facts: Facts<'_>, observation: Option<Observation<'_>>) {
        self.cache.pane(
            &mut self.core,
            facts,
            observation,
            wall_clock_ms,
            self.clock_origin.elapsed().as_millis() as u64,
        );
    }
}

/// Frame delivery docking: the tabs' script and strategy alarms go to the
/// alert owner, which decides what sounds and shows. Answers every script
/// alarm delivered this frame, for the journal.
pub(super) fn deliver(
    owners: &mut super::workspace_runtime::WorkspaceRuntime,
    audio: &mut super::replay_and_history::AlertState,
    toast: &mut crate::surfaces::ToastSurface,
    popup: &mut Popup,
) -> Vec<quantick_stores::script_alarms::ScriptAlarmEntry> {
    let (runtime, tabs) = (&mut owners.alerts, &mut owners.tabs);
    let raised: Vec<_> = (tabs.iter_mut())
        .flat_map(|tab| {
            let panes = tab.panes_mut();
            let alarms: Vec<_> = panes.flat_map(|p| p.indicators.drain_alarms()).collect();
            let labels = &tab.core.alarm_labels;
            alarms.into_iter().filter_map(|alarm| labels.raise(alarm))
        })
        .collect();
    let strategy_cues: Vec<_> = (tabs.iter_mut())
        .flat_map(|tab| tab.core.market.drain_alarms())
        .collect();
    let mono_ms = runtime.clock_origin.elapsed().as_millis() as u64;
    let frame =
        (runtime.core).deliver_frame(audio, raised, strategy_cues, wall_clock_ms(), mono_ms);
    notify(toast, popup, frame.notices);
    frame.scripts
}

type Popup = crate::surfaces::Adapter<
    quantick_ui_model::agent_popup::Model,
    crate::surfaces::agent_popup::View,
>;

/// Show the owner's notices on the window's toast and popup lanes, in order.
pub(super) fn notify(
    toast: &mut crate::surfaces::ToastSurface,
    popup: &mut Popup,
    notices: Vec<quantick_stores::alerts::Notice>,
) {
    use quantick_stores::alerts::Notice;
    for notice in notices {
        match notice {
            Notice::Toast(text) => {
                crate::surfaces::toast::note(toast, text, std::time::Instant::now())
            }
            Notice::Popup { title, message } => {
                let author = "Local alert".to_owned();
                let shown = crate::control::AgentPopup {
                    title,
                    message,
                    author,
                };
                let _ = popup.update(quantick_ui_model::agent_popup::Intent::Show(shown));
            }
        }
    }
}

impl quantick_control_handlers::alerts::AlertDefinitionsPort for WorkspaceCalls<'_> {
    fn alert_open(&mut self) -> Result<(), AlertError> {
        apply_alert_request(self.wiring(), crate::surfaces::alerts::Request::opening());
        Ok(())
    }
    fn alert_resolve_target(
        &mut self,
        selector: DrawingSelector,
    ) -> Result<DurableDrawingRef, TargetResolveError> {
        self.layout().resolve_alert_target(selector)
    }
    fn alert_runtime(&mut self) -> &mut quantick_stores::alerts::AlertRuntime {
        &mut self.runtime.alerts.core
    }
}

pub(crate) fn context(
    tab: &crate::shell::Tab,
    pane: &crate::pane::ChartPane,
    tab_id: u64,
    display_offset_minutes: i32,
) -> crate::surfaces::alerts::Context {
    use quantick_alerts::MarketRef;
    crate::surfaces::alerts::Context {
        market: MarketRef {
            source: crate::strategy_anchors::TabCore::alert_source(
                &tab.core.active,
                tab.link.replay_path(),
            )
            .to_context(),
            symbol: tab.core.active.1.clone(),
            aggregation: pane.series.bar_config(),
        },
        price: quantick_chart::market_fold::last_price(&pane.series.state),
        utc_ms: wall_clock_ms(),
        display_offset_minutes,
        drawings: crate::surfaces::alerts::DrawingChoice::of_drawings(
            &pane.drawings,
            tab_id,
            pane.id,
        ),
    }
}

/// The window's side of an alert request: the layout ports a target resolves
/// through, the dock the manager opens on, and the alert owner.
pub(super) struct RequestAdapter<'a> {
    pub(super) layout: super::layout_wiring::LayoutAdapter<'a>,
    pub(super) dock: &'a mut crate::surfaces::dock::DockSurface,
    pub(super) alerts: &'a mut quantick_stores::alerts::AlertRuntime,
}

fn request_adapter(
    wiring: super::indicator_wiring::IndicatorWiring<'_>,
) -> (RequestAdapter<'_>, &mut quantick_ui_model::alerts::State) {
    let host = RequestAdapter {
        layout: layout_adapter!(wiring.runtime, wiring.surfaces),
        dock: &mut wiring.surfaces.dock,
        alerts: &mut wiring.runtime.alerts.core,
    };
    (host, &mut wiring.surfaces.alerts.model_state)
}

impl quantick_control_handlers::alerts::AlertDefinitionsPort for RequestAdapter<'_> {
    fn alert_resolve_target(
        &mut self,
        selector: DrawingSelector,
    ) -> Result<DurableDrawingRef, TargetResolveError> {
        self.layout.resolve_alert_target(selector)
    }
    fn alert_runtime(&mut self) -> &mut quantick_stores::alerts::AlertRuntime {
        self.alerts
    }
}

impl requests::RequestHost for RequestAdapter<'_> {
    fn reveal_dock(&mut self) {
        self.dock.reveal_collapsed();
    }
    fn shown_panes(&self) -> Vec<requests::ShownPane> {
        let tabs = &*self.layout.tabs;
        let active = tabs.active_id();
        let mut panes = Vec::new();
        for (tab_index, (tab_id, tab)) in tabs.iter_with_ids().enumerate() {
            let focused = (tab_id == active).then(|| tab.focused_pane().id);
            panes.extend(tab.panes().map(|(pane, _)| requests::ShownPane {
                tab_index,
                pane_id: pane.id,
                key: pane.layout.drawings_key.clone(),
                focused: focused == Some(pane.id),
                drawings: requests::ShownDrawing::of_shown(&pane.drawings),
            }));
        }
        panes
    }
    fn select_copy(&mut self, copy: requests::DrawingCopy) {
        let tabs = &mut *self.layout.tabs;
        tabs.select(copy.tab_index);
        if let Some(tab) = tabs.get_mut(copy.tab_index) {
            tab.aim_drawing_at(copy.pane_id);
            if let Some(pane) = tab.panes_mut().find(|pane| pane.id == copy.pane_id) {
                pane.drawings.select(Some(copy.index));
            }
        }
    }
    fn note(&mut self, message: String) {
        crate::surfaces::toast::note(self.layout.toast, message, std::time::Instant::now());
    }
}

pub(super) fn apply_alert_request(
    wiring: super::indicator_wiring::IndicatorWiring<'_>,
    request: crate::surfaces::alerts::Request,
) {
    let (mut host, model) = request_adapter(wiring);
    requests::apply(model, &mut host, request);
}

/// After the dock: another open dock tab closes the manager, and the manager
/// reserves its space after the permanent right rail, before chart layout.
pub(super) fn after_dock(
    runtime: &mut super::workspace_runtime::WorkspaceRuntime,
    surfaces: &mut crate::surfaces::Surfaces,
    ui: &mut eframe::egui::Ui,
) -> Vec<quantick_ui_model::HandCall> {
    if surfaces.dock.tab().is_some() {
        surfaces.alerts.close_manager();
    }
    if !surfaces.alerts.is_open() {
        return Vec::new();
    }
    let tab = &runtime.tabs[runtime.tabs.active_index()];
    let context = context(
        tab,
        tab.pane(tab.focused_side()),
        runtime.tabs.active_id(),
        runtime.tz.minutes(),
    );
    let response = crate::surfaces::alerts::draw_manager_panel(
        &mut surfaces.alerts,
        ui,
        &runtime.alerts.core.book,
        runtime.alerts.core.error.as_ref(),
        Some(&context),
    );
    quantick_ui_model::late_effects::LateEffects::fold(response.model_effects).calls
}

/// The context bar's Create alert: open the editor on the resolved drawing.
pub(super) fn open_drawing_target(
    selector: DrawingSelector,
    wiring: super::indicator_wiring::IndicatorWiring<'_>,
) {
    let (mut host, model) = request_adapter(wiring);
    requests::open_drawing(model, &mut host, selector);
}
