//! The FLOW pane's drawing: each frame's regional spheres tessellated once per
//! cached key, then painted as meshes. The headless builders in
//! `quantick_chart::flow_scene::execution` decide every colour and position;
//! this keeps what egui draws, tessellates the rims and lays out the text.
use crate::scene_painter::{self, FontMeasure, egui_mesh, flow_rect};
use eframe::egui::{
    self,
    cache::{ComputerMut, FrameCache},
};
use quantick_appearance::scene::ScenePrim;
use quantick_chart::flow_execution::{FlowExecutionGeometry, FlowPresentation, FlowRunCache};
use quantick_chart::flow_scene::execution::{self, RunBuilder};
use quantick_orderflow::projection::flow_tape::FlowTapeFrame;
use std::{
    collections::BTreeMap,
    hash::{Hash, Hasher},
    sync::{Arc, OnceLock, Weak},
};

/// The drawing each look last painted, by the look's hash, in one temp slot.
/// A look nobody paints any more leaves with its drawing: egui collects only
/// persisted temp values, so a slot per look would grow by one entry every
/// frame a divider drag or a resize changes the clip.
#[derive(Clone, Default)]
struct LastPainted(BTreeMap<u64, Weak<FlowDrawing>>);

struct Entry {
    // Keep the allocation identity alive without retaining its source members.
    _source: Weak<FlowTapeFrame>,
    mesh: OnceLock<Arc<FlowDrawing>>,
}
#[derive(Default)]
struct Computer;
#[derive(Clone, Copy)]
struct Key<'a> {
    frame: &'a Arc<FlowTapeFrame>,
    geometry: FlowExecutionGeometry,
    clip: egui::Rect,
    backing: Option<egui::Color32>,
    background: egui::Color32,
    tick: Option<quantick_orderflow::TickLook>,
    /// The pixel density tick rims and labels follow; regional geometry is logical.
    density: Option<u32>,
    appearance: usize,
}
impl Key<'_> {
    /// All but the frame and the camera: what a drawing keeps the runs of the one before by.
    fn look(&self) -> impl Hash + std::fmt::Debug {
        let (min, max) = (self.clip.min, self.clip.max);
        let corners = [min.x, min.y, max.x, max.y].map(f32::to_bits);
        let tick = self.tick.map(|(style, theme)| (style.fingerprint(), theme));
        (
            corners,
            self.backing,
            self.background,
            tick,
            self.density,
            self.appearance,
        )
    }
}
impl Hash for Key<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(self.frame).hash(state);
        self.geometry.fingerprint().hash(state);
        self.look().hash(state);
    }
}
impl ComputerMut<Key<'_>, Arc<Entry>> for Computer {
    fn compute(&mut self, key: Key<'_>) -> Arc<Entry> {
        Arc::new(Entry {
            _source: Arc::downgrade(key.frame),
            mesh: OnceLock::new(),
        })
    }
}
type Cache = FrameCache<Arc<Entry>, Computer>;

pub(crate) fn cached_flow(
    painter: &egui::Painter,
    history: egui::Rect,
    frame: &Arc<FlowTapeFrame>,
    geometry: FlowExecutionGeometry,
    background: egui::Color32,
    backing: Option<egui::Color32>,
    tick: Option<quantick_orderflow::TickLook>,
) -> Arc<FlowDrawing> {
    let appearance = crate::theme::get(painter.ctx());
    let clip = history.intersect(painter.clip_rect());
    let key = Key {
        frame,
        geometry,
        clip,
        appearance: Arc::as_ptr(&appearance) as usize,
        backing,
        background,
        tick,
        density: tick.map(|_| painter.ctx().pixels_per_point().to_bits()),
    };
    let ctx = painter.ctx();
    let entry = ctx.memory_mut(|memory| Arc::clone(memory.caches.cache::<Cache>().get(key)));
    let slot = egui::Id::unique("quantick_flow_last_painted");
    let look = egui::Id::unique(key.look()).value();
    // Build outside the Context memory lock. Logical sector vertices use only
    // WHITE_UV, independent of pixel density and the growing font atlas.
    Arc::clone(entry.mesh.get_or_init(|| {
        let (plan, viewport_frame) = geometry.presentation(
            frame,
            tick.map(|(style, _)| style),
            [clip.min.into(), clip.max.into()],
        );
        let previous = ctx.data(|data| {
            let painted = data.get_temp::<LastPainted>(slot)?;
            painted.0.get(&look).and_then(Weak::upgrade)
        });
        let displayed = viewport_frame.as_deref().unwrap_or(frame);
        let (made, held) = ((displayed, plan), previous.as_deref());
        let mut drawing = FlowDrawing::with_appearance(
            made,
            (background, backing),
            tick,
            (painter, history),
            held,
            appearance,
        );
        drawing.viewport_frame = viewport_frame;
        let drawing = Arc::new(drawing);
        ctx.data_mut(|data| {
            let painted = &mut data.get_temp_mut_or_default::<LastPainted>(slot).0;
            painted.retain(|_, drawing| drawing.strong_count() > 0);
            painted.insert(look, Arc::downgrade(&drawing));
        });
        drawing
    }))
}

/// One FLOW frame as every frame paints it, built once per cached drawing: each pass's
/// runs, their sectors then their rims as egui would tessellate them, and placed labels.
pub(crate) struct FlowDrawing {
    pub plan: FlowPresentation,
    /// The area painted in, which clips every pass and holds the labels.
    pub history: egui::Rect,
    /// Each run's pass, then its sectors and rims, keyed for the next drawing to keep.
    runs: FlowRunCache<Arc<[egui::Mesh; 2]>>,
    /// Exact presentation frame when the current camera resizes tick spheres.
    pub viewport_frame: Option<Arc<FlowTapeFrame>>,
    labels: Vec<ScenePrim>,
    appearance: Arc<crate::theme::Palette>,
}

impl FlowDrawing {
    fn with_appearance(
        (frame, plan): (&FlowTapeFrame, FlowPresentation),
        (background, backing): (egui::Color32, Option<egui::Color32>),
        tick_look: Option<quantick_orderflow::TickLook>,
        (painter, history): (&egui::Painter, egui::Rect),
        previous: Option<&Self>,
        appearance: Arc<crate::theme::Palette>,
    ) -> Self {
        let previous = previous.filter(|held| Arc::ptr_eq(&held.appearance, &appearance));
        let ctx = painter.ctx();
        let options = ctx.options(|o| o.tessellation_options);
        let mut tessellator =
            egui::epaint::Tessellator::new(ctx.pixels_per_point(), options, [1, 1], Vec::new());
        tessellator.set_clip_rect(history.intersect(painter.clip_rect()));
        let colors = (background.to_array(), backing.map(|color| color.to_array()));
        let builder = RunBuilder::new(frame, colors, tick_look, &appearance.resolved);
        let keys = plan.region_keys(frame, tick_look.is_some());
        let empty = FlowRunCache::default();
        let held = previous.map_or(&empty, |previous| &previous.runs);
        let runs = held.rebuild(keys, |cut| {
            let run = builder.run(&plan.regions[cut]);
            let mut rim = egui::Mesh::default();
            for ring in &run.rims {
                let stroke = egui::Stroke::new(ring.width, scene_painter::egui_color(ring.ink));
                let shape = egui::Shape::circle_stroke(ring.center.into(), ring.radius, stroke);
                tessellator.tessellate_shape(shape, &mut rim);
            }
            Arc::new([egui_mesh(&run.sectors, egui::Pos2::ZERO), rim])
        });
        let measure = FontMeasure(ctx, &appearance);
        let area = [history.min.into(), history.max.into()];
        let placed = execution::placed_labels((frame, &plan), tick_look, area, &measure);
        Self {
            runs,
            labels: execution::label_prims(&placed, &appearance.resolved),
            history,
            viewport_frame: None,
            appearance,
            plan,
        }
    }

    /// The pass's runs, sectors then rims, on FLOW's two white texels in
    /// turn, so egui moves each whole into a primitive of its own.
    pub fn paint(&self, painter: &egui::Painter, foreground: bool) {
        let clip = painter.with_clip_rect(self.history);
        let texels = flow_texels(painter.ctx());
        let pass = self
            .runs
            .runs()
            .iter()
            .filter(|run| run.0 == usize::from(foreground));
        let sectors = pass.clone().map(|run| &run.1[0]);
        let meshes = sectors.chain(pass.map(|run| &run.1[1]));
        for (index, mesh) in meshes.filter(|mesh| !mesh.is_empty()).enumerate() {
            let mut mesh = mesh.clone();
            mesh.texture_id = texels[index % 2];
            clip.add(egui::Shape::mesh(mesh));
        }
    }

    /// Labels finish the candle pass, so no candle contour crosses a quantity.
    /// Each is a shadow then a text of one string: laid out once, painted twice.
    pub fn paint_labels(&self, painter: &egui::Painter) {
        let clip = painter.with_clip_rect(self.history);
        for pair in self.labels.as_chunks::<2>().0 {
            let [ScenePrim::Text(shadow), ScenePrim::Text(run)] = pair else {
                continue;
            };
            let font = self.appearance.font_at(run.font, run.size);
            let ink = scene_painter::color(&self.appearance, run.ink);
            let galley = clip.layout_no_wrap(run.text.clone(), font, ink);
            let under = scene_painter::color(&self.appearance, shadow.ink);
            clip.galley_with_override_text_color(shadow.at.into(), galley.clone(), under);
            clip.galley(run.at.into(), galley, ink);
        }
    }
}

/// FLOW's two white texels: egui copies consecutive meshes of one texture and clip
/// into one buffer each frame, but moves runs drawn on the two in turn. White under
/// `WHITE_UV`, like the font atlas's texel, so every triangle paints its vertex colour.
pub(crate) fn flow_texels(ctx: &egui::Context) -> [egui::TextureId; 2] {
    let id = egui::Id::unique("flow white texels");
    if let Some(held) = ctx.data(|data| data.get_temp::<[egui::TextureHandle; 2]>(id)) {
        return held.each_ref().map(egui::TextureHandle::id);
    }
    let white = || egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
    let options = egui::TextureOptions::LINEAR;
    let held = ["flow texel", "flow texel 2"].map(|name| ctx.load_texture(name, white(), options));
    ctx.data_mut(|data| data.insert_temp(id, held.clone()));
    held.each_ref().map(egui::TextureHandle::id)
}

/// Earned inner circumferences and first-contour labels over the regional bubbles.
pub(crate) fn draw_flow_perimeters(
    painter: &egui::Painter,
    history: egui::Rect,
    frame: &FlowTapeFrame,
    presentation: &FlowPresentation,
) {
    let palette = crate::theme::get(painter.ctx());
    let measure = FontMeasure(painter.ctx(), &palette);
    let prims = execution::perimeter_prims(
        frame,
        presentation,
        flow_rect(history),
        &palette.resolved,
        &measure,
    );
    scene_painter::paint(
        &painter.with_clip_rect(history),
        egui::Pos2::ZERO,
        &prims,
        &palette,
    );
}

#[cfg(test)]
#[path = "tests/flow_shims.rs"]
mod shims;
#[cfg(test)]
use shims::*;
#[cfg(test)]
#[path = "tests/flow_drawing_cache.rs"]
mod cache_tests;
#[cfg(test)]
#[path = "tests/flow_drawing_execution.rs"]
mod execution_tests;
