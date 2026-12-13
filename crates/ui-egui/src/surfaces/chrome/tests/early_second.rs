//! Test-only edge panel registered through the shared catalog.
use crate::panel_test_support::ShowInRoot as _;
use eframe::egui;
use quantick_ui_model::chrome_early_second::{Effects, Intent, Model, State};
#[derive(Default)]
pub(crate) struct View {
    pub painted: Option<egui::Rect>,
}
impl crate::surfaces::View<Model> for View {
    fn id(&self) -> &'static str {
        "chrome_early_second"
    }
    fn paint(
        &mut self,
        state: &State,
        target: &mut crate::surfaces::ViewContext<'_>,
        _: Option<&crate::surfaces::SurfaceEnv<'_>>,
    ) -> Option<Intent> {
        self.painted = None;
        if !state.visible {
            return None;
        }
        self.painted = Some(
            egui::Panel::top(self.id())
                .exact_size(29.0)
                .resizable(false)
                .frame(egui::Frame::NONE)
                .show_in_root(target.context(), |_| {})
                .response
                .rect,
        );
        Some(Intent::Add(1))
    }
}
pub(crate) fn effects(effects: Effects) -> crate::surfaces::SurfaceResponse {
    crate::surfaces::SurfaceResponse {
        model_effects: vec![quantick_ui_model::HostEffect::ChromeEarlySecond(effects)],
    }
}
