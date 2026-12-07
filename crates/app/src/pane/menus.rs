//! The pane's context menus: the egui side of what a right-click offers.
//!
//! `quantick_ui_model::pane_menu` reads the pane's facts and the headless
//! model owns capture, selection, rename and confirmation state. This adapter
//! hands the facts to the described menu, and `menu_renderer` draws it; the
//! pane executes its domain commands. The paper ticket's trade section belongs to its tab-owned host.
//!
//! No hook is declared or read here: `pane.rs` names every `QUANTICK_*` it
//! mentions in a comment only, so the generated registry is unchanged by this
//! module existing.

use eframe::egui;

use crate::orderflow_view::OrderflowView;
use crate::paper_trading::PaperTrading;

use super::PaneContextMenu;

pub(crate) use quantick_chart_interaction::pane::MenuIntent as PaneMenuIntent;
use quantick_chart_interaction::pane::{Intent, Model, update};
use quantick_chart_interaction::pane_menu as menu;
use quantick_ui_model::pane_menu::{PaneMenuRead, facts};

/// The host that still draws, and writes, its own entries in the menu.
pub(crate) struct PaneMenuHosts<'a> {
    pub(crate) paper: &'a mut PaperTrading,
}

impl PaneContextMenu {
    pub(crate) fn draw_layer_menu(
        &mut self,
        ui: &mut egui::Ui,
        view: &PaneMenuRead<'_, OrderflowView>,
        model: &mut Model,
        hosts: PaneMenuHosts<'_>,
    ) -> Vec<PaneMenuIntent> {
        let facts = facts(view, model);
        let _ = update(
            model,
            Intent::RefreshMenu {
                drawing: facts
                    .drawing
                    .as_ref()
                    .map(|drawing| drawing.drawing.clone()),
            },
        );
        #[cfg(test)]
        {
            self.menu_rects.clear();
            self.layer_menu_rects.clear();
            self.object_rects.clear();
        }
        let entries = menu::describe(model, &facts);
        super::menu_renderer::render(ui, self, model, &entries, Some(hosts.paper))
    }
}
