//! Test-only entry points the drawing's tests share.
use super::*;
pub(super) use quantick_chart::flow_execution::FlowDisc;
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::projection::flow_tape::FlowTapeDot;

pub(super) const FLOW_FILL_OPACITY: f32 = quantick_orderflow::config::dressing::flow::PEAK_OPACITY;
pub(super) const FLOW_OFFSET: egui::Vec2 = egui::vec2(
    quantick_chart::flow_execution::FLOW_EXECUTION_OFFSET[0],
    quantick_chart::flow_execution::FLOW_EXECUTION_OFFSET[1],
);

pub(super) fn premultiplied([r, g, b, a]: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_premultiplied(r, g, b, a)
}

/// One factual gross-area disc, as paint places it.
pub(super) fn flow_disc(dot: &FlowTapeDot, center: egui::Pos2) -> Option<FlowDisc> {
    FlowDisc::new(dot, center.into())
}

pub(super) fn draw_flow_executions(
    painter: &egui::Painter,
    rect: egui::Rect,
    lane_width: f32,
    frame: &FlowTapeFrame,
    _config: &HeatmapConfig,
    backing: Option<egui::Color32>,
    center: impl FnMut(&FlowTapeDot) -> Option<egui::Pos2>,
) {
    let history = rect.with_max_x(rect.right() - lane_width);
    painter
        .with_clip_rect(history)
        .add(egui::Shape::mesh(flow_mesh(
            history, frame, backing, center,
        )));
}

pub(super) fn flow_mesh(
    history: egui::Rect,
    frame: &FlowTapeFrame,
    backing: Option<egui::Color32>,
    mut center: impl FnMut(&FlowTapeDot) -> Option<egui::Pos2>,
) -> egui::Mesh {
    let plan = FlowPresentation::new(frame, [history.min.into(), history.max.into()], |dot| {
        center(dot).map(Into::into)
    });
    let ctx = egui::Context::default();
    let painter = ctx.layer_painter(egui::LayerId::background());
    let background = backing.unwrap_or(crate::theme::CANVAS);
    let look = (background, backing);
    let drawing = FlowDrawing::styled((frame, plan), look, None, (&painter, history), None);
    let [mut mesh, peaks] = drawing.meshes();
    mesh.append(peaks);
    mesh
}

/// Neutral isolation composed into the earned sectors.
pub(super) fn flow_colors(backing: Option<egui::Color32>, oversized: bool) -> [egui::Color32; 2] {
    quantick_orderflow::config::dressing::flow::colors(
        backing.map(|color| color.to_array()),
        oversized,
        false,
    )
    .map(premultiplied)
}

impl FlowDrawing {
    /// `painter` lends tessellation and fonts; `history` is the area painted in.
    pub(super) fn styled(
        made: (&FlowTapeFrame, FlowPresentation),
        look: (egui::Color32, Option<egui::Color32>),
        tick_look: Option<quantick_orderflow::TickLook>,
        at: (&egui::Painter, egui::Rect),
        previous: Option<&Self>,
    ) -> Self {
        let appearance = crate::theme::get(at.0.ctx());
        Self::with_appearance(made, look, tick_look, at, previous, appearance)
    }

    /// Each pass's runs joined into one mesh, sectors then rims, as painted.
    pub(super) fn meshes(&self) -> [egui::Mesh; 2] {
        std::array::from_fn(|pass| {
            let mut mesh = egui::Mesh::default();
            for part in [0, 1] {
                for (_, run) in self.runs.runs().iter().filter(|(at, _)| *at == pass) {
                    mesh.append_ref(&run[part]);
                }
            }
            mesh
        })
    }
}
