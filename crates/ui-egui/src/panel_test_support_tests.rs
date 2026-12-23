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

    /// A pass whose only content is a central panel.
    fn panel_pass(&self, input: egui::RawInput, add: impl FnMut(&mut egui::Ui))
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

    fn panel_pass(
        &self,
        input: egui::RawInput,
        mut add: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        self.test_pass(input, |ctx| {
            egui::CentralPanel::default().show_in_root(ctx, &mut add);
        })
    }
}

/// The rect the panels shown before left over.
pub(crate) fn rest_of(ctx: &egui::Context) -> egui::Rect {
    let rest = egui::CentralPanel::default().frame(egui::Frame::NONE);
    rest.show_in_root(ctx, |ui| ui.max_rect()).inner
}

/// A view target on the pass's root `Ui`, where 0.29's panels sat on the `Context`.
pub(crate) fn in_root<R>(
    ctx: &egui::Context,
    paint: impl FnOnce(&mut crate::surfaces::ViewContext<'_>) -> R,
) -> R {
    ctx.root_ui(|ui| paint(&mut crate::surfaces::ViewContext { ctx, ui: Some(ui) }))
}

/// Show a probe panel in the target's `Ui`, or the root when it has none.
pub(crate) trait ShowInTarget {
    fn show_in_target(self, target: &mut crate::surfaces::ViewContext<'_>) -> egui::Rect;
}

impl ShowInTarget for egui::Panel {
    fn show_in_target(self, target: &mut crate::surfaces::ViewContext<'_>) -> egui::Rect {
        match target.ui.as_deref_mut() {
            Some(ui) => self.show(ui, |_| {}).response.rect,
            None => self.show_in_root(target.ctx, |_| {}).response.rect,
        }
    }
}

/// Where the root-`Ui` panel salted `salt` was last laid out: 0.38 keys a
/// panel's state by its parent `Ui`, where 0.29 keyed it by the bare id.
pub(crate) fn root_panel_rect(ctx: &egui::Context, salt: egui::Id) -> Option<egui::Rect> {
    let id = ctx.viewport_id().root_ui_id().with(salt);
    egui::containers::panel::PanelState::load(ctx, id).map(|state| state.outer_rect)
}
