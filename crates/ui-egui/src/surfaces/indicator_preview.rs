//! Watermark painting over the host's authoritative preview rectangle.
use super::{SurfaceEnv, SurfaceResponse, ViewContext};
use crate::theme;
use eframe::egui;
use quantick_ui_model::indicator_preview::{Intent, Model, State, Target};

const WATERMARK_TOP_OFFSET_PX: f32 = 34.0;
const WATERMARK_FONT_PX: f32 = 13.0;
const WATERMARK_TEXT: &str = "PREVIEW — settings not applied";

#[derive(Default)]
pub(crate) struct View;

impl super::View<Model> for View {
    fn id(&self) -> &'static str {
        "indicator-preview-watermark"
    }

    #[cfg(any(feature = "harness", test))]
    fn apply_env_hook(&mut self, _: &SurfaceEnv<'_>) -> Option<Intent> {
        Some(Intent::Force(
            quantick_feed::hooks::captured::var("QUANTICK_INDICATOR_PREVIEW")
                .is_some_and(|value| value == "1"),
        ))
    }

    fn paint_updated(
        &mut self,
        session: &mut quantick_ui_model::UpdateSession<'_, Model>,
        target: &mut ViewContext<'_>,
        env: Option<&SurfaceEnv<'_>>,
    ) {
        let Some(env) = env else {
            return;
        };
        let preview_available = env.indicator_preview_area.is_some();
        let focused_available = env.focused_chart_area.is_some();
        if (
            session.state().preview_available,
            session.state().focused_available,
        ) != (preview_available, focused_available)
        {
            session.update(Intent::Refresh {
                preview_available,
                focused_available,
            });
        }
        self.paint(session.state(), target, Some(env));
    }

    fn paint(
        &mut self,
        state: &State,
        target: &mut ViewContext<'_>,
        env: Option<&SurfaceEnv<'_>>,
    ) -> Option<Intent> {
        let env = env?;
        let rect = match state.target {
            Target::None => None,
            Target::Preview => env.indicator_preview_area,
            Target::Focused => env.focused_chart_area,
        }?;
        let ctx = target.context();
        let palette = theme::get(ctx);
        // A label-only layer introduces no pointer hit-test rectangle.
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique(self.id()),
        ));
        let prims = quantick_appearance::chrome_scene::preview_watermark(
            crate::scene_painter::boxed(rect),
            WATERMARK_TOP_OFFSET_PX,
            WATERMARK_TEXT,
            WATERMARK_FONT_PX,
        );
        crate::scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);
        None
    }
}

pub(crate) fn effects(_: ()) -> SurfaceResponse {
    SurfaceResponse::default()
}

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=1`: Shows the unapplied-draft watermark over the focused chart for legibility checks. A
    /// real preview needs an open settings dialog, a changed value and a worker reply. The settings
    /// launch hook only opens the dialog, so enabling both hooks still forces the watermark on the
    /// focused pane. A real preview takes precedence on its chosen pane.
    "QUANTICK_INDICATOR_PREVIEW"
];

#[cfg(test)]
#[path = "indicator_preview_tests.rs"]
mod indicator_preview_tests;
