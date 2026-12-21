//! Feed the Settings model its owners' values and carry out what its rows ask.
use eframe::egui;
use quantick_control_handlers::settings::SettingsOwner as _;
use quantick_control_wire::settings_sections::{SettingsAct, SettingsSection};
use quantick_ui_model::settings_window::{Action, AgentNote, Effects, Facts, Intent, Model};
use quantick_ui_model::{HostEffect, Slot};

use crate::app::workspace_calls::WorkspaceCalls;
use crate::surfaces::access_panel::AccessPanel;
use crate::surfaces::{Adapter, ViewContext, settings_window::View};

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

/// Draw Settings, which is up, on the window that owns it; returns any row acts
/// for the caller to send through [`quantick_shell_runtime::ui_commands::execute`].
pub(in crate::app) fn draw(desk: &mut WorkspaceCalls, ctx: &egui::Context) -> Vec<SettingsAct> {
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
    let mut row_acts = Vec::new();
    for effect in response.model_effects {
        if let HostEffect::SettingsWindow(Effects { action: Some(act) }) = effect {
            match act {
                Action::Row(row) => row_acts.push(row),
                other => settle(desk, ctx, other),
            }
        }
    }
    row_acts
}

/// Carry out the Agent access acts, the window's own: the desk door a
/// connection holds cannot reach them. A row act travels as
/// [`quantick_ui_model::command::UiCommand::Settings`], which [`draw`] returns.
pub(in crate::app) fn settle(desk: &mut WorkspaceCalls, ctx: &egui::Context, action: Action) {
    match (action, desk.control.control_access.as_mut()) {
        (Action::OpenAgentAccess, Some(_)) => {
            (desk.surfaces.access_panel).update(quantick_ui_model::access_panel::Intent::Open);
        }
        (Action::AgentSwitch(on), Some(access)) => access.set_switch(ctx, on),
        (Action::Row(_), _) | (_, None) => {}
    }
}
