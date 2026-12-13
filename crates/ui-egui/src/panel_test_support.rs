//! egui 0.38 shows a panel inside a `Ui`, not on the `Context`. Tests that
//! drive a bare pass from a `Context` reach that pass's root `Ui` here, so a
//! stack of panels still shares one root, as 0.29's context-level panels did.

use eframe::egui;

/// Show a panel in the pass's root `Ui`.
pub(crate) trait ShowInRoot {
    fn show_in_root<R>(
        self,
        ctx: &egui::Context,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R>;
}

impl ShowInRoot for egui::CentralPanel {
    fn show_in_root<R>(
        self,
        ctx: &egui::Context,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R> {
        ctx.root_ui(|ui| self.show(ui, add))
    }
}

impl ShowInRoot for egui::Panel {
    fn show_in_root<R>(
        self,
        ctx: &egui::Context,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R> {
        ctx.root_ui(|ui| self.show(ui, add))
    }
}
