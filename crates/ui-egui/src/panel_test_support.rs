//! egui 0.38 shows a panel inside a `Ui`, not on the `Context`. Tests that
//! drive a bare pass from a `Context` reach that pass's root `Ui` here, so a
//! stack of panels still shares one root, as 0.29's context-level panels did.
//! A test pass also drops the texture uploads no test applies.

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

/// [`egui::Context::run_pass`] for a test, which has no GPU to upload the
/// pass's textures to: egui 0.36 (#8356) panics when a `FullOutput` drops
/// with texture deltas left unapplied, so they are cleared here.
pub(crate) trait TestPass {
    fn test_pass(&self, input: egui::RawInput, run: impl FnMut(&egui::Context))
    -> egui::FullOutput;
}

impl TestPass for egui::Context {
    fn test_pass(
        &self,
        input: egui::RawInput,
        run: impl FnMut(&egui::Context),
    ) -> egui::FullOutput {
        let mut output = self.run_pass(input, run);
        output.textures_delta.clear();
        output
    }
}
