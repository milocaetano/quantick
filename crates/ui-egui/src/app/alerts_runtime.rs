//! The window's side of the workspace alert host
//! ([`quantick_shell_runtime::alerts_host`]): the toast and popup lanes its
//! notices land on, the dock it reveals, and the manager panel it paints
//! after the dock.
use quantick_control_wire::alerts::DrawingSelector;
use quantick_shell_runtime::alerts_host::{RequestAdapter, context, take_deleted_targets};
use quantick_shell_runtime::metrics::{instant_now, wall_clock_ms};
use quantick_ui_model::alerts::requests;

pub(super) type Popup = crate::surfaces::Adapter<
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
    use quantick_ui_model::agent_popup::Intent;
    for notice in notices {
        match notice {
            Notice::Toast(text) => crate::surfaces::toast::note(toast, text, instant_now()),
            Notice::Popup { title, message } => {
                let _ = popup.update(Intent::alert(title, message));
            }
            Notice::Held(held) => {
                let _ = popup.update(Intent::lock(held.title, held.message, held.update));
            }
        }
    }
}

/// The window's side of an alert request over its layout adapter and dock,
/// beside the alert surface's model.
fn request_adapter(
    wiring: super::indicator_wiring::IndicatorWiring<'_>,
) -> (
    impl requests::RequestHost,
    &mut quantick_ui_model::alerts::State,
) {
    let surfaces = wiring.surfaces;
    let chrome = super::layout_wiring::LayoutLender {
        drawing_chrome: &mut surfaces.drawing_chrome,
        toast: &mut surfaces.toast,
        dialogs: &mut surfaces.layout_dialogs,
        indicator_settings: &mut surfaces.indicator_settings,
    };
    let dock = &mut surfaces.dock;
    let host = RequestAdapter {
        layout: quantick_shell_runtime::workspace_owners::layout_adapter(wiring.runtime, chrome),
        reveal_dock: move || dock.reveal_collapsed(),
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
) -> Vec<quantick_control_wire::command::Invoke> {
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
    quantick_ui_model::late_effects::LateEffects::fold(response.model_effects).alert_invokes
}

/// The context bar's alarm clock on the selected drawing.
pub(super) fn open_drawing_target(
    selector: DrawingSelector,
    wiring: super::indicator_wiring::IndicatorWiring<'_>,
) {
    let alerts = wiring.runtime.alerts.core.book.views().unwrap_or_default();
    let (mut host, model) = request_adapter(wiring);
    requests::open_drawing(model, &mut host, selector, alerts);
}

/// Remove the alerts of the drawings the trader or a call deleted.
pub(super) fn drop_deleted_drawing_alerts(app: &mut crate::app::QuantickApp) {
    let deleted = take_deleted_targets(&mut app.runtime.tabs);
    if deleted.is_empty() {
        return;
    }
    let alerts = app.runtime.alerts.core.book.views().unwrap_or_default();
    let named = {
        let (mut host, _) = request_adapter(app.indicator_wiring());
        requests::orphaned(&mut host, &alerts, &deleted)
    };
    if named.is_empty() {
        return;
    }
    let count = named.len();
    let command = quantick_alerts::AlertCommand::DeleteMany(named);
    let note = match app.runtime.alerts.core.command(command, wall_clock_ms()) {
        Ok(_) => requests::removed_note(count),
        Err(error) => format!("Alerts on the deleted drawing were not removed: {error:?}"),
    };
    crate::surfaces::toast::append(&mut app.surfaces.toast, note, instant_now());
}
