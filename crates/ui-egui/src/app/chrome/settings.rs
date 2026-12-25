//! Feed the Settings model its owners' values and carry out what its rows ask.
use eframe::egui;
use quantick_control_handlers::settings::SettingsOwner as _;
use quantick_control_wire::command::Invoke;
use quantick_control_wire::settings_sections::SettingsSection;
use quantick_ui_model::settings_window::{Action, AgentNote, Effects, Facts, Intent, Model};
use quantick_ui_model::{HostEffect, Slot};

use crate::app::{control_host::NOT_INSTALLED, instant_now, workspace_calls::WorkspaceCalls};
use crate::surfaces::access_panel::AccessPanel;
use crate::surfaces::{Adapter, ViewContext, settings_window::View, toast};

/// Bring Settings up on `section`, on this window.
pub(in crate::app) fn open(
    menu: &mut crate::app::menu_bar::WindowMenuState,
    settings: &mut Adapter<Model, View>,
    viewport: egui::ViewportId,
    section: SettingsSection,
) {
    menu.windows_viewport = Some(viewport);
    settings.update(Intent::Open(section));
}

/// Draw Settings, which is up, on the window that owns it; returns the calls
/// its rows asked for, for the caller to run as the trader's hand.
pub(in crate::app) fn draw(desk: &mut WorkspaceCalls, ctx: &egui::Context) -> Vec<Invoke> {
    let readings = desk.owners_mut().readings();
    let access = desk.control.control_access.as_ref();
    let facts = Box::new(Facts {
        readings,
        agent: access.map(AccessPanel::panel_facts).unwrap_or_default(),
        agent_note: access.and_then(|gate| AgentNote::of(gate.start_error(), gate.status_note())),
    });
    desk.surfaces.settings_window.update(Intent::Observe(facts));
    let response =
        (desk.surfaces).draw_slot_unscoped(Slot::Settings, &mut ViewContext { ctx, ui: None });
    let mut calls = Vec::new();
    for effect in response.model_effects {
        if let HostEffect::SettingsWindow(Effects { action: Some(act) }) = effect {
            match act.invoke() {
                Some(call) => calls.push(call),
                None => settle(desk, ctx, act),
            }
        }
    }
    calls
}

/// Carry out the Agent access acts, the window's own: the desk door a
/// connection holds cannot reach them. [`draw`] returns the rest as calls.
pub(in crate::app) fn settle(desk: &mut WorkspaceCalls, ctx: &egui::Context, action: Action) {
    match (action, desk.control.control_access.as_mut()) {
        (Action::OpenAgentAccess, Some(_)) => {
            (desk.surfaces.access_panel).update(quantick_ui_model::access_panel::Intent::Open);
        }
        (Action::AgentSwitch(on), Some(access)) => access.set_switch(ctx, on),
        (Action::Row(_) | Action::Theme(_), _) => {}
        (_, None) => toast::note(&mut desk.surfaces.toast, NOT_INSTALLED, instant_now()),
    }
}
