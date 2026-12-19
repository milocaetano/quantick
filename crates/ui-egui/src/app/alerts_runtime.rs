//! The window's side of the workspace alert host
//! ([`quantick_shell_runtime::alerts_host`]): the toast and popup lanes its
//! notices land on, the dock it reveals, the control port over the window's
//! calls, and the manager panel it paints after the dock.
use super::workspace_calls::WorkspaceCalls;
use quantick_alerts::{AlertError, DurableDrawingRef};
use quantick_control_wire::alerts::{DrawingSelector, TargetResolveError};
use quantick_shell_runtime::alerts_host::{AlertChrome, context};
use quantick_shell_runtime::metrics::instant_now;
use quantick_ui_model::alerts::requests;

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
            Notice::Toast(text) => crate::surfaces::toast::note(toast, text, instant_now()),
            Notice::Popup { title, message } => {
                let author = "Local alert".to_owned();
                let shown = quantick_control_wire::notify::AgentPopup {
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

/// The window's side of an alert request over its layout adapter and dock.
type RequestAdapter<'a> = quantick_shell_runtime::alerts_host::RequestAdapter<
    'a,
    crate::shell::EguiShell,
    super::layout_wiring::LayoutLender<'a>,
    DockLender<'a>,
>;

/// The dock an alert request reveals, borrowed for one request.
struct DockLender<'a>(&'a mut crate::surfaces::dock::DockSurface);

impl AlertChrome for DockLender<'_> {
    fn reveal_dock(&mut self) {
        self.0.reveal_collapsed();
    }
}

fn request_adapter(
    wiring: super::indicator_wiring::IndicatorWiring<'_>,
) -> (RequestAdapter<'_>, &mut quantick_ui_model::alerts::State) {
    let surfaces = wiring.surfaces;
    let chrome = super::layout_wiring::LayoutLender {
        drawing_chrome: &mut surfaces.drawing_chrome,
        toast: &mut surfaces.toast,
        dialogs: &mut surfaces.layout_dialogs,
        indicator_settings: &mut surfaces.indicator_settings,
    };
    let host = RequestAdapter {
        layout: quantick_shell_runtime::workspace_owners::layout_adapter(wiring.runtime, chrome),
        dock: DockLender(&mut surfaces.dock),
    };
    (host, &mut surfaces.alerts.model_state)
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
