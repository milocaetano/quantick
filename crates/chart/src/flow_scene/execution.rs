//! FLOW's regional execution spheres as a scene: each run's sectors as a
//! mesh and its rims as rings, the quantity labels placed beside, and the
//! first-contour perimeters. The window tessellates the rings and keeps what
//! it drew by run key; every colour and position is decided here.

use super::bubble::{SPHERE_LIGHT_OFFSET, SphereShading, add_sector, bubble_colors};
use super::bubbles::{LABEL_MAX_HEIGHT_SCALE, LABEL_MAX_WIDTH_SCALE, LABEL_SHADOW_OFFSET_PX};
use super::heatmap::palette_of;
use crate::flow_execution::{
    FlowDisc, FlowPresentation, FlowQuantityLabel, FlowRegionRole, FlowRegionVisual,
    place_quantity_labels_until_miss,
};
use crate::flow_geometry::FlowRect;
use quantick_appearance::color::RgbaExt as _;
use quantick_appearance::scene::{Align, Ink, Mesh, ScenePrim, TextMeasure, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, ResolvedTheme, Token};
use quantick_orderflow::TickLook;
use quantick_orderflow::config::dressing::inner_perimeter_quads;
use quantick_orderflow::config::painting::{
    LABEL_FONT_SCALE, LABEL_MAX_FONT_PX, LABEL_MIN_FONT_PX, PIE_START_ANGLE,
};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::flow_tape::FlowTapeFrame;

/// Text size of the first-contour quantity label, in points.
const OPENING_LABEL_FONT_PX: f32 = 11.0;
/// Drop-shadow offset behind the first-contour quantity label, in pixels.
const OPENING_LABEL_SHADOW_OFFSET: [f32; 2] = [1.0, 1.0];

/// A placed quantity label: where its text goes, and the label.
pub type PlacedLabel = ([f32; 2], FlowQuantityLabel);

/// One circle outline: centre, radius, width and colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rim {
    pub center: [f32; 2],
    pub radius: f32,
    pub width: f32,
    pub ink: PremultipliedRgba,
}

/// One run's geometry: its sectors, then its rims.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunScene {
    pub sectors: Mesh,
    pub rims: Vec<Rim>,
}

/// What every run of one drawing shares: the colours, the lighting and the
/// frame its regions read.
pub struct RunBuilder<'a> {
    frame: &'a FlowTapeFrame,
    canvas: [u8; 4],
    underlay: Option<[u8; 4]>,
    resolved: &'a ResolvedTheme,
    tick: Option<(quantick_orderflow::BubbleStyle, super::bubble::BubbleColors)>,
    flat: bool,
}

impl<'a> RunBuilder<'a> {
    #[must_use]
    pub fn new(
        frame: &'a FlowTapeFrame,
        (canvas, underlay): ([u8; 4], Option<[u8; 4]>),
        tick_look: Option<TickLook>,
        resolved: &'a ResolvedTheme,
    ) -> Self {
        let tick = tick_look.map(|(tick, theme)| {
            let mut style = OrderflowRenderStyle::default();
            style.resolve_palette(theme, &resolved.orderflow);
            (
                tick.bubbles(),
                bubble_colors(&palette_of(&style), &tick.bubbles()),
            )
        });
        // A palette that rims its bubbles (the lit flow pane's) draws them flat.
        let flat = tick
            .as_ref()
            .is_some_and(|(_, colors)| colors.flat_rims.is_some());
        Self {
            frame,
            canvas,
            underlay,
            resolved,
            tick,
            flat,
        }
    }

    /// Peak spheres fill by imbalance: `strength` is 1 for every other look.
    fn shade(&self, color: PremultipliedRgba, strength: f32) -> SphereShading {
        match &self.tick {
            Some((style, _)) if self.flat => {
                SphereShading::flat(color).faded(style.opacity * strength)
            }
            Some((style, _)) => SphereShading::sphere(color, style).faded(style.opacity * strength),
            None => SphereShading::flat(color),
        }
    }

    /// One run's `regions`, sectors and rims.
    #[must_use]
    pub fn run(&self, regions: &[FlowRegionVisual]) -> RunScene {
        let frame = self.frame;
        let light = if self.tick.is_some() {
            SPHERE_LIGHT_OFFSET
        } else {
            0.0
        };
        let mut run = RunScene::default();
        for region in regions {
            let disc = region.disc;
            let colors = match &self.tick {
                Some((_, colors)) => [colors.buy, colors.sell],
                None => region
                    .regional_fill_with(frame, self.canvas, self.underlay, self.resolved)
                    .map(PremultipliedRgba::from_premultiplied),
            };
            if let Some((style, tick_colors)) = &self.tick
                && disc.radius >= style.detail_min_radius
            {
                let side = frame.dots[region.dot_index].dominant_side();
                let edge = tick_colors.edge(side, disc.radius);
                for (radius, width, ink, alpha) in edge.rings(disc.radius, tick_colors.separator) {
                    run.rims.push(Rim {
                        center: disc.center,
                        radius,
                        width,
                        ink: ink.gamma_multiply(alpha),
                    });
                }
            }
            let strength = frame.peak_fill_strength(&frame.dots[region.dot_index]);
            for (side, angle, sweep) in region.sectors(frame, PIE_START_ANGLE) {
                let color = self.shade(colors[side], strength);
                add_sector(
                    &mut run.sectors,
                    disc.center,
                    disc.radius,
                    angle,
                    sweep,
                    color,
                    light,
                );
            }
        }
        run
    }
}

/// `plan`'s quantity labels, fitted to their spheres and placed in `area` apart.
pub fn placed_labels(
    (frame, plan): (&FlowTapeFrame, &FlowPresentation),
    tick_look: Option<TickLook>,
    area: [[f32; 2]; 2],
    measure: &dyn TextMeasure,
) -> Vec<PlacedLabel> {
    let labels = plan.quantity_labels(frame, tick_look.map(|(tick, _)| tick));
    place_labels(labels, area, measure, frame.view.region.divides_at_peaks())
}

/// `labels` fitted to their spheres by `measure` and placed in `area` apart.
pub fn place_labels(
    labels: Vec<FlowQuantityLabel>,
    area: [[f32; 2]; 2],
    measure: &dyn TextMeasure,
    stop_at_miss: bool,
) -> Vec<PlacedLabel> {
    let fit = [LABEL_MAX_WIDTH_SCALE, LABEL_MAX_HEIGHT_SCALE];
    let size = |label: &FlowQuantityLabel| {
        measure.measure(&label.text, FontRole::ChartLabel, label_font_size(label))
    };
    place_quantity_labels_until_miss(labels, area, fit, size, stop_at_miss)
}

fn label_font_size(label: &FlowQuantityLabel) -> f32 {
    (label.radius * LABEL_FONT_SCALE).clamp(LABEL_MIN_FONT_PX, LABEL_MAX_FONT_PX)
}

fn text(at: [f32; 2], text: String, ink: PremultipliedRgba, font: (FontRole, f32)) -> ScenePrim {
    ScenePrim::Text(TextRun {
        at,
        text,
        ink: Ink::Rgba(ink),
        align: Align::TopLeft,
        font: font.0,
        size: font.1,
    })
}

/// A shadowed label: the shadow first, so the text finishes over it.
fn shadowed(
    (pos, label): (&[f32; 2], &str),
    offset: [f32; 2],
    (shadow, ink): (PremultipliedRgba, PremultipliedRgba),
    font: (FontRole, f32),
    prims: &mut Vec<ScenePrim>,
) {
    let under = [pos[0] + offset[0], pos[1] + offset[1]];
    prims.push(text(under, label.to_owned(), shadow, font));
    prims.push(text(*pos, label.to_owned(), ink, font));
}

/// The placed `labels`, each over its shadow.
#[must_use]
pub fn label_prims(labels: &[PlacedLabel], resolved: &ResolvedTheme) -> Vec<ScenePrim> {
    let (shadow, ink) = (
        resolved.color(Token::QuantityShadow),
        resolved.color(Token::TextPrimary),
    );
    let mut prims = Vec::with_capacity(labels.len() * 2);
    for placed in labels {
        let font = (FontRole::ChartLabel, label_font_size(&placed.1));
        shadowed(
            (&placed.0, &placed.1.text),
            LABEL_SHADOW_OFFSET_PX,
            (shadow, ink),
            font,
            &mut prims,
        );
    }
    prims
}

/// Opening regions' inner circumferences and first-contour labels, in
/// `history`, which also bounds the labels.
#[must_use]
pub fn perimeter_prims(
    frame: &FlowTapeFrame,
    presentation: &FlowPresentation,
    history: FlowRect,
    resolved: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let (buy_ink, sell_ink) = (
        resolved.color(Token::FlowBuy),
        resolved.color(Token::FlowSell),
    );
    let (shadow, ink) = (
        resolved.color(Token::TextShadow),
        resolved.color(Token::TextPrimary),
    );
    let (width, height) = (history.right - history.left, history.bottom - history.top);
    let mut prims = Vec::new();
    for region in presentation
        .regions
        .iter()
        .filter(|region| region.role == FlowRegionRole::Opening)
    {
        let dot = &frame.dots[region.dot_index];
        let disc = region.disc;
        let (buy, sell) = dot.side_shares();
        let mut mesh = Mesh::default();
        let mut angle = f64::from(PIE_START_ANGLE);
        for (share, color) in [(buy, buy_ink), (sell, sell_ink)] {
            let sweep = share * std::f64::consts::TAU;
            add_perimeter(&mut mesh, disc, angle, sweep, color);
            angle += sweep;
        }
        prims.push(ScenePrim::Mesh(mesh));
        let clipped = disc_clipped(history, disc);
        let label = format!(
            "First {}{}",
            quantick_engine::display::display_decimal(dot.mark.quantity),
            if clipped { " (clipped)" } else { "" }
        );
        let font = (FontRole::ChartAxis, OPENING_LABEL_FONT_PX);
        let [w, h] = measure.measure(&label, font.0, font.1);
        if w <= width && h <= height {
            let origin = label_origin(history, disc.center, [w, h]);
            shadowed(
                (&origin, &label),
                OPENING_LABEL_SHADOW_OFFSET,
                (shadow, ink),
                font,
                &mut prims,
            );
        }
    }
    prims
}

/// Whether the disc's bounding box leaves `history`.
pub(super) fn disc_clipped(history: FlowRect, disc: FlowDisc) -> bool {
    let half = (disc.radius * 2.0) * 0.5;
    let [cx, cy] = disc.center;
    let inside = |x: f32, y: f32| {
        history.left <= x && x <= history.right && history.top <= y && y <= history.bottom
    };
    !(inside(cx - half, cy - half) && inside(cx + half, cy + half))
}

/// Where a `size` label centred on `center` sits, held inside `history`.
pub(super) fn label_origin(history: FlowRect, [cx, cy]: [f32; 2], [w, h]: [f32; 2]) -> [f32; 2] {
    [
        cx.clamp(history.left + w * 0.5, history.right - w * 0.5) - w * 0.5,
        cy.clamp(history.top + h * 0.5, history.bottom - h * 0.5) - h * 0.5,
    ]
}

// Explicit annular triangles keep every vertex within the volume radius;
// a centred stroke would inflate the outer edge and tiny marks.
pub(super) fn add_perimeter(
    mesh: &mut Mesh,
    disc: FlowDisc,
    angle: f64,
    sweep: f64,
    color: PremultipliedRgba,
) {
    for quad in inner_perimeter_quads(disc.radius, angle, sweep, true) {
        let base = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
        for [x, y] in quad {
            mesh.vertices
                .push(([disc.center[0] + x, disc.center[1] + y], color));
        }
        mesh.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}
