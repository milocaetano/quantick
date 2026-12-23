//! The question before a saved chart leaves the canvas: the window dimmed and
//! the doomed chart outlined in red behind the window's one modal.

use eframe::egui;
use quantick_ui_model::canvas_capabilities::answer_capability;
use quantick_workspace::canvas::{RemoveAnswer, RemovePrompt};

use crate::pane_menu::{PaneMenus, danger_ink};
use crate::theme;
use quantick_ui_model::remove_chart::{Effects, Intent, Model, question};

#[derive(Default)]
pub(crate) struct View;
impl super::View<Model> for View {
    fn id(&self) -> &'static str {
        "remove_chart"
    }
}

pub(crate) fn effects(answer: Effects) -> super::SurfaceResponse {
    super::SurfaceResponse {
        model_effects: vec![super::HostEffect::RemoveChart(answer)],
    }
}

/// Paint the dialog over `doomed` and emit its clicked or keyboard input.
pub(crate) fn draw(
    ctx: &egui::Context,
    prompt: &RemovePrompt,
    doomed: egui::Rect,
    menus: &mut PaneMenus,
) -> Option<Intent> {
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("remove_chart_scrim"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
            let palette = theme::get(ctx);
            let prims = quantick_appearance::chrome_scene::remove_chart_scrim(
                crate::scene_painter::boxed(screen),
                crate::scene_painter::boxed(doomed),
                crate::scene_painter::premultiplied(danger_ink(ui)).into(),
            );
            crate::scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
        });
    let question = question(prompt);
    let answer = crate::widgets::ask_noting(ctx, &question, &mut |at, rect| {
        let choice = RemoveAnswer::ALL[at];
        let id = format!("remove_chart.{}", choice.id());
        menus.publish(id, choice.label(), rect, answer_capability(choice));
    });
    answer.map(|at| Intent::Answer {
        clicked: Some(RemoveAnswer::ALL[at]),
        escaped: false,
    })
}
