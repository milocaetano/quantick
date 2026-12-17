//! The gateway's seat on this window: the access over the window's port, the
//! window read as the gateway's source, and the egui half of a capture. The
//! seat itself, its frame drain and its evidence are
//! `quantick_shell_runtime::control_hosting::gateway`'s.

use quantick_control_handlers::semantic::{SelectionIdentity, SemanticSource, SemanticTab};
use quantick_control_wire::{interaction::SelectionSnapshot, scene::SceneSnapshot};
use quantick_shell_runtime::control_hosting::gateway::{GatewayWindow, semantic};

use crate::app::{ControlWindow, control_host::ControlPort};
use crate::shell::EguiShell;

use super::interaction::{selection_identity, selection_snapshot};

mod panel;
pub(crate) use panel::AccessPanel;
#[cfg(test)]
pub(crate) use panel::assert_native_panel_widgets;
mod screenshot;
#[cfg(test)]
pub(crate) use screenshot::deliver_screenshot;
pub(crate) use screenshot::{harvest_screenshot, request_capture};

/// Wake `ctx` when the gateway's workers have something for it.
#[cfg(test)]
pub(crate) fn repaint(ctx: &eframe::egui::Context) -> impl Fn() + Send + Sync + 'static {
    let ctx = ctx.clone();
    move || ctx.request_repaint()
}

/// The access over this window.
pub(crate) type ControlAccess =
    quantick_shell_runtime::control_hosting::gateway::ControlAccess<ControlWindow>;

/// Take a mark of what is under the pointer (`attention.mark.create`).
pub(crate) const MARK_SHORTCUT: eframe::egui::KeyboardShortcut =
    eframe::egui::KeyboardShortcut::new(eframe::egui::Modifiers::CTRL, eframe::egui::Key::M);

impl GatewayWindow for dyn ControlPort {
    type Shell = EguiShell;
    fn control_tabs(&self) -> &crate::app::arrangement_host::ArrangementHost {
        self.tab_reads().tabs()
    }
    fn scene_snapshot(&self) -> SceneSnapshot {
        super::scene::scene_snapshot(self)
    }
    fn file_asset_bubbles(&mut self) {
        self.tabs_mut().file_asset_bubbles();
    }
}

impl SemanticSource for ControlWindow {
    fn active_tab_id(&self) -> u64 {
        self.tab_reads().tabs().active_id()
    }
    fn focused_pane_id(&self) -> u64 {
        let tabs = self.tab_reads().tabs();
        let active = &tabs[self
            .tab_reads()
            .active_tab_index()
            .min(tabs.len().saturating_sub(1))];
        active.pane(active.focused_side()).id
    }
    fn selection(&self) -> SelectionIdentity {
        selection_identity(self)
    }
    fn selection_snapshot(&self) -> SelectionSnapshot {
        selection_snapshot(self)
    }
    fn tab_count(&self) -> usize {
        self.tab_reads().tabs().len()
    }
    fn visit_tabs(&self, visit: &mut dyn FnMut(&dyn SemanticTab)) {
        semantic::visit_tabs(self.tab_reads().tabs(), visit);
    }
}

#[cfg(test)]
mod tests;
