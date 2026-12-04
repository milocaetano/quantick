//! One bubble as a scene: its halo, rim, sphere shading, consumption crown or
//! front, impact ring and fold ring.
//!
//! [`bubble`] is the one door both the live chart and the settings preview
//! draw through, which is what keeps the preview honest. Every crown
//! calculation is shared with the headless order-flow configuration.

use quantick_appearance::color::{PremultipliedRgba, RgbaExt as _};
use quantick_appearance::scene::{Ink, Mesh, ScenePrim, Stroke};
use quantick_engine::Side;
pub use quantick_orderflow::bubble_radius;
use quantick_orderflow::config::crown::{
    CROWN_BACKING_PX, CROWN_MIN_ARC_PX, CROWN_PIP_RADIUS_PX, crown_alpha, crown_center_angle,
    crown_geometry,
};
pub use quantick_orderflow::config::dressing::{
    FLAT_RIM_PX, HOLLOW_FILL_ALPHA, RIM_ALPHA, SPHERE_LIGHT_OFFSET, front_half_length, halo_alpha,
    hollow_ring_width, impact_ring_alpha, sphere_segments, trail_half_height,
};
use quantick_orderflow::config::painting::{
    FOLD_RING_ALPHA, FOLD_RING_GAP, FOLD_RING_WIDTH, PIE_START_ANGLE,
};
use quantick_orderflow::config::theme::{OrderflowRenderStyle, Palette, finite_unit, mix_rgb};
use quantick_orderflow::{
    BubbleRenderMode, BubbleStyle, ConsumptionMark, INV_PHI, bubble_halo_padding,
    bubble_impact_ring_padding,
};

/// The bubble colours ([`quantick_orderflow::config::BubbleColors`]) in the
/// scene's.
pub type BubbleColors = quantick_orderflow::config::BubbleColors<PremultipliedRgba>;

/// The panel's bubble overrides laid over `palette`.
#[must_use]
pub fn bubble_colors(palette: &Palette<PremultipliedRgba>, bubbles: &BubbleStyle) -> BubbleColors {
    BubbleColors::resolve(
        palette,
        bubbles,
        |[r, g, b]| PremultipliedRgba::from_rgb(r, g, b),
        |c| [c.r(), c.g(), c.b()],
    )
}

/// The depth palette and bubble colours of `style`.
#[must_use]
pub fn style_colors(style: &OrderflowRenderStyle) -> BubbleColors {
    bubble_colors(&super::heatmap::palette_of(style), &style.bubbles)
}

fn ink(color: PremultipliedRgba) -> Ink {
    Ink::Rgba(color)
}

fn stroke(width: f32, color: PremultipliedRgba) -> Stroke {
    Stroke {
        width,
        ink: ink(color),
    }
}

/// The consumption crown: an open arc outside the rim, on the side of the
/// book the print ate, whose length carries how much of it matched.
///
/// Additive rather than subtractive — the arc is the side colour pushed toward
/// white — because the canvas is nearly black and the layer underneath is the
/// only one carrying liquidity. A dark mark here is invisible over the canvas
/// and a hole punched in the book everywhere else, which is what the vertical
/// front it replaces had become.
fn crown(
    prims: &mut Vec<ScenePrim>,
    center @ [cx, cy]: [f32; 2],
    radius: f32,
    side: Side,
    matched: f32,
    (color, backing): (PremultipliedRgba, PremultipliedRgba),
) {
    if !center.iter().all(|c| c.is_finite()) || !radius.is_finite() || radius <= 0.0 {
        return;
    }
    let geometry = crown_geometry(radius, matched);
    let color = color.gamma_multiply(crown_alpha(matched));
    let pole = crown_center_angle(side);
    if geometry.arc_length() < CROWN_MIN_ARC_PX {
        let at = [
            cx + pole.cos() * geometry.arc_radius,
            cy + pole.sin() * geometry.arc_radius,
        ];
        prims.push(ScenePrim::Circle(at, CROWN_PIP_RADIUS_PX, ink(color)));
        return;
    }
    // The arc is a slice of a circle of this radius, so it inherits the same
    // segment budget and spends only its own share of it.
    let full = sphere_segments(geometry.arc_radius);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a segment count is a small positive whole number"
    )]
    let segments =
        (((full as f32) * (geometry.sweep / std::f32::consts::TAU)).ceil() as usize).max(3);
    let start = pole - geometry.sweep / 2.0;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a segment index is a small whole number"
    )]
    let points: Vec<[f32; 2]> = (0..=segments)
        .map(|index| {
            let angle = start + geometry.sweep * (index as f32 / segments as f32);
            [
                cx + angle.cos() * geometry.arc_radius,
                cy + angle.sin() * geometry.arc_radius,
            ]
        })
        .collect();
    prims.push(ScenePrim::Line(
        points.clone(),
        stroke(geometry.width + CROWN_BACKING_PX, backing),
    ));
    prims.push(ScenePrim::Line(points, stroke(geometry.width, color)));
}

/// The consumption trail leaking to the right of a bubble, stopped at
/// `right_edge` so it never paints past the chart.
#[must_use]
pub fn trail_rect(
    [x, y]: [f32; 2],
    half_length: f32,
    trail_length: f32,
    right_edge: f32,
) -> [f32; 4] {
    [
        x,
        y - half_length,
        (x + trail_length).min(right_edge),
        y + half_length,
    ]
}

/// The side colour pushed toward white for a sphere's lit core.
#[must_use]
pub fn sphere_core_color(color: PremultipliedRgba, highlight: f32) -> PremultipliedRgba {
    let [r, g, b] = mix_rgb(
        [color.r(), color.g(), color.b()],
        [255, 255, 255],
        highlight,
    );
    PremultipliedRgba::from_rgb(r, g, b)
}

/// The side colour pushed toward black for a sphere's rim.
#[must_use]
pub fn sphere_edge_color(color: PremultipliedRgba, shading: f32) -> PremultipliedRgba {
    let [r, g, b] = mix_rgb([color.r(), color.g(), color.b()], [0, 0, 0], shading);
    PremultipliedRgba::from_rgb(r, g, b)
}

/// The three colours a shaded bubble interpolates between: lit core, side
/// colour, darkened rim.
#[derive(Debug, Clone, Copy)]
pub struct SphereShading {
    pub core: PremultipliedRgba,
    pub body: PremultipliedRgba,
    pub edge: PremultipliedRgba,
}

impl SphereShading {
    /// One colour used three times, which flattens the gradient. This is how
    /// the flat render mode draws its pie without a second tessellator.
    #[must_use]
    pub const fn flat(color: PremultipliedRgba) -> Self {
        Self {
            core: color,
            body: color,
            edge: color,
        }
    }

    /// A side colour lit from the upper left.
    #[must_use]
    pub fn sphere(color: PremultipliedRgba, bubbles: &BubbleStyle) -> Self {
        Self {
            core: sphere_core_color(color, bubbles.sphere_highlight),
            body: color,
            edge: sphere_edge_color(color, bubbles.sphere_shading),
        }
    }

    /// The same shading behind the bubble's configured fill alpha.
    #[must_use]
    pub fn faded(self, opacity: f32) -> Self {
        Self {
            core: self.core.gamma_multiply(opacity),
            body: self.body.gamma_multiply(opacity),
            edge: self.edge.gamma_multiply(opacity),
        }
    }
}

/// Append one shaded circular sector to `mesh`: a triangle fan from the offset
/// lit core through a full-brightness ring to the darkened rim, limited to
/// `sweep` radians from `start_angle`. Vertex colours do all the shading, so
/// the 3D look costs one small mesh — no texture, no per-pixel work — and
/// overlapping bubbles keep a visible boundary because each rim is darker than
/// its neighbour's body.
///
/// A whole bubble is one sector sweeping `TAU`; a two-sided bubble is two
/// sectors sharing a centre, each shaded in its own side's colour.
pub fn add_shaded_sector(
    mesh: &mut Mesh,
    center: [f32; 2],
    radius: f32,
    start_angle: f32,
    sweep: f32,
    shading: SphereShading,
) {
    add_sector(
        mesh,
        center,
        radius,
        start_angle,
        sweep,
        shading,
        SPHERE_LIGHT_OFFSET,
    );
}

/// [`add_shaded_sector`] with the lit core `light_offset` of the radius off
/// the centre.
pub fn add_sector(
    mesh: &mut Mesh,
    center: [f32; 2],
    radius: f32,
    start_angle: f32,
    sweep: f32,
    shading: SphereShading,
    light_offset: f32,
) {
    let SphereShading { core, body, edge } = shading;
    let Some(sector) = quantick_orderflow::config::dressing::SectorGeometry::new(
        center,
        radius,
        start_angle,
        sweep,
        light_offset,
        core == body && body == edge,
    ) else {
        return;
    };
    let base = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
    sector.for_each_vertex(|point, role| {
        mesh.vertices.push((point, [core, body, edge][role]));
    });
    sector.for_each_triangle(|[a, b, c]| {
        mesh.indices
            .extend_from_slice(&[base + a, base + b, base + c]);
    });
}

/// One aggression bubble, already placed in screen space.
#[derive(Debug, Clone, Copy)]
pub struct BubbleMark {
    pub center: [f32; 2],
    pub radius: f32,
    pub side: Side,
    /// Normalized print size, which opens up the halo.
    pub size: f32,
    /// Fraction of the print matched against resting liquidity, when it ate
    /// any. `None` draws no consumption marks.
    pub matched: Option<f32>,
    /// `[0,1]` share of the quantity buyers took. Anything strictly between
    /// the ends is a bubble carrying both sides, drawn as a pie.
    pub buy_share: f32,
    /// How many separate marks the frame's budget folded into this one; zero
    /// on a bubble that is what it looks like.
    pub folded: u32,
}

/// How much of the dressing a bubble earns at its size.
#[derive(Debug, Clone, Copy)]
struct Look {
    /// Big enough for the halo, rim and impact ring.
    dressed: bool,
    /// Two-sided and readable: drawn as a pie.
    mixed: bool,
    /// A small buy, drawn as an open ring.
    hollow: bool,
    /// Shaded as a sphere.
    sphere: bool,
    /// Big enough to say "this one is big".
    haloed: bool,
    buy_share: f32,
}

impl Look {
    fn of(mark: &BubbleMark, bubbles: &BubbleStyle, flat_rim: bool) -> Self {
        let radius = mark.radius;
        // Small prints are the common case on a busy tape: one cheap dot each.
        // The full dressing (halo, rim, impact ring — and sphere shading, which
        // is unreadable at dot size anyway) is reserved for bubbles big enough to
        // read it, which also keeps the per-frame tessellation budget flat no
        // matter how fast the tape runs.
        let dressed = radius >= bubbles.detail_min_radius;
        // A bubble carrying both sides shows their proportion as pie sectors, but
        // only where a proportion can actually be read. Two floors, both needed:
        // `readable_min_radius` is the dedicated "too small to read" threshold, and
        // `dressed` keeps the cheap one-circle path intact on a dense tape, which
        // some presets deliberately extend by setting the dressing radius below the
        // minimum. Under either floor the mark is the dot it has always been, in
        // the dominant side's colour.
        let buy_share = finite_unit(mark.buy_share);
        let mixed =
            dressed && radius >= bubbles.readable_min_radius && buy_share > 0.0 && buy_share < 1.0;
        // Shape carries the side exactly where colour stops doing it: below the
        // readability floor a green speck and a red speck are the same speck, and
        // an open ring is not. Gated on that floor rather than on `dressed`,
        // because a sphere-heavy look sets the dressing radius low on purpose and
        // would otherwise leave every bubble solid. A pie is above that same floor
        // by construction, so the two never contend for one bubble.
        let hollow = bubbles.hollow_small_buys
            && matches!(mark.side, Side::Buy)
            && radius < bubbles.readable_min_radius;
        // A palette that rims its bubbles (the lit flow pane's) draws them flat.
        let sphere =
            !hollow && dressed && bubbles.render_mode == BubbleRenderMode::Sphere && !flat_rim;
        // The halo says "this one is big", so it is gated on size rather than
        // merely scaled with it: the top rung of the φ ladder, `max / φ`. Under a
        // gate it is a handful of prints a minute; under none it was a fog beneath
        // every speck on the tape, which is the same ink spent to say nothing.
        let haloed = !hollow && dressed && radius >= bubbles.max_radius * INV_PHI;
        Self {
            dressed,
            mixed,
            hollow,
            sphere,
            haloed,
            buy_share,
        }
    }
}

/// Draw one bubble: halo, fill, rim and — when the print ate resting
/// liquidity — the consumption mark and the impact ring.
///
/// The live chart and the settings preview both draw through here, so the
/// preview cannot drift into showing something the chart does not draw. The
/// trail is the one mark left out: on the chart every trail is batched into a
/// single mesh behind all the bubbles, which is a draw-order decision rather
/// than a per-bubble one.
pub fn bubble(
    prims: &mut Vec<ScenePrim>,
    mark: BubbleMark,
    bubbles: &BubbleStyle,
    colors: &BubbleColors,
) {
    let BubbleMark {
        center,
        radius,
        side,
        size,
        matched,
        folded,
        ..
    } = mark;
    let color = colors.for_side(side);
    let edge = colors.edge(side, radius);
    let look = Look::of(&mark, bubbles, edge.flat_rim.is_some());
    if look.haloed && bubbles.halo_strength > 0.0 {
        let halo = color.gamma_multiply(halo_alpha(size, bubbles));
        prims.push(ScenePrim::Circle(
            center,
            radius + bubble_halo_padding(radius),
            ink(halo),
        ));
    }
    // The dark hair between the mark and the heat behind it. Skipped on the
    // cheap-dot path, which stays a single circle per print.
    if look.dressed || look.hollow {
        let hair = edge.separator;
        prims.push(ScenePrim::Ring(
            center,
            radius + hair / 2.0,
            stroke(hair, colors.separator),
        ));
    }
    body(prims, &mark, look, bubbles, colors);
    // A sphere's rim adopts the darkened edge colour: the dark separator is
    // what keeps two overlapping same-side bubbles readable as two. A rimmed
    // palette's flat bubble always wears its darker rim, outline or none.
    let (rim, least) = match edge.flat_rim {
        Some(rim) => (rim, FLAT_RIM_PX),
        None if look.sphere => (sphere_edge_color(color, bubbles.sphere_shading), 0.0),
        None => (color, 0.0),
    };
    let width = bubbles.outline_width.max(least);
    if !look.hollow && look.dressed && width > 0.0 {
        let line = stroke(width, rim.gamma_multiply(RIM_ALPHA));
        prims.push(ScenePrim::Ring(center, radius, line));
    }
    // A fold is not a print, and must not read as one. The budget merges marks
    // rather than discarding them — nothing a trader needs is ever missing —
    // but a merged bubble carrying a quantity that never crossed the tape at
    // once, sized as if it had, is exactly the harm this whole change exists
    // to prevent. So a fold wears a ring; the count itself lives in the
    // bubble's own label, as `⊕4` against a cluster's `×4`.
    if folded > 1 {
        let faded = color.gamma_multiply(FOLD_RING_ALPHA * bubbles.opacity);
        prims.push(ScenePrim::Ring(
            center,
            radius + FOLD_RING_GAP,
            stroke(FOLD_RING_WIDTH, faded),
        ));
    }
    // This print ate resting liquidity at this exact price.
    if let Some(matched_fraction) = matched {
        consumption(
            prims,
            &mark,
            matched_fraction,
            look.dressed,
            bubbles,
            colors,
        );
    }
}

/// The bubble's fill: an open ring, one shaded mesh, or one cheap disc.
fn body(
    prims: &mut Vec<ScenePrim>,
    mark: &BubbleMark,
    look: Look,
    bubbles: &BubbleStyle,
    colors: &BubbleColors,
) {
    let (center, radius) = (mark.center, mark.radius);
    let color = colors.for_side(mark.side);
    if look.hollow {
        let ring = hollow_ring_width(radius);
        let fill = color.gamma_multiply(bubbles.opacity * HOLLOW_FILL_ALPHA);
        prims.push(ScenePrim::Circle(center, radius, ink(fill)));
        // Stroked on the inside of the radius, so a hollow bubble occupies
        // exactly the area its quantity earned.
        let line = stroke(ring, color.gamma_multiply(bubbles.opacity));
        prims.push(ScenePrim::Ring(
            center,
            (radius - ring / 2.0).max(0.5),
            line,
        ));
    } else if look.mixed || look.sphere {
        // Shading is what tells the two modes apart: a sphere reads its core,
        // body and rim colours, a flat bubble uses one colour three times.
        let shaded = |color: PremultipliedRgba| {
            if look.sphere {
                SphereShading::sphere(color, bubbles)
            } else {
                SphereShading::flat(color)
            }
            .faded(bubbles.opacity)
        };
        // Two sectors for a pie, one whole disc for everything else. A zero
        // sweep draws nothing, so the second entry costs nothing when unused.
        let sectors = if look.mixed {
            [
                (look.buy_share * std::f32::consts::TAU, colors.buy),
                ((1.0 - look.buy_share) * std::f32::consts::TAU, colors.sell),
            ]
        } else {
            [(std::f32::consts::TAU, color), (0.0, color)]
        };
        // Sized once for a shaded disc, so the fan never regrows mid-build.
        let segments = sphere_segments(radius);
        let mut mesh = Mesh {
            vertices: Vec::with_capacity(2 * segments + 6),
            indices: Vec::with_capacity(9 * segments + 9),
        };
        let mut angle = PIE_START_ANGLE;
        for (sweep, side_color) in sectors {
            add_shaded_sector(&mut mesh, center, radius, angle, sweep, shaded(side_color));
            angle += sweep;
        }
        prims.push(ScenePrim::Mesh(mesh));
    } else {
        let fill = color.gamma_multiply(bubbles.opacity);
        prims.push(ScenePrim::Circle(center, radius, ink(fill)));
    }
}

/// A print's consumption mark, crown or front, then its impact ring.
fn consumption(
    prims: &mut Vec<ScenePrim>,
    mark: &BubbleMark,
    matched_fraction: f32,
    dressed: bool,
    bubbles: &BubbleStyle,
    colors: &BubbleColors,
) {
    let (center @ [cx, cy], radius, side) = (mark.center, mark.radius, mark.side);
    match bubbles.consumption_mark {
        // The crown lives outside the rim, so it costs the disc nothing and
        // the smallest prints can still afford their pip.
        ConsumptionMark::Crown => crown(
            prims,
            center,
            radius,
            side,
            matched_fraction,
            (colors.crown_for_side(side), colors.crown_backing),
        ),
        // The old vertical front, for a preset that asked for it by name. It
        // outgrows its own bubble by construction, so it stays behind the
        // dressing gate, where the bubble is at least big enough to carry it.
        ConsumptionMark::Front if dressed => {
            let half_length = front_half_length(radius, bubbles);
            prims.push(ScenePrim::Segment(
                [[cx, cy - half_length], [cx, cy + half_length]],
                stroke(bubbles.front_width, colors.front),
            ));
        }
        ConsumptionMark::Front | ConsumptionMark::None => {}
    }
    if dressed && bubbles.show_impact_ring {
        let faded = colors
            .front
            .gamma_multiply(impact_ring_alpha(matched_fraction));
        prims.push(ScenePrim::Ring(
            center,
            radius + bubble_impact_ring_padding(radius),
            stroke(bubbles.impact_ring_width, faded),
        ));
    }
}

/// `center_x` moved left just enough that a disc of `radius` ends at
/// `right`; unchanged when it already does.
#[must_use]
pub fn inside_right_edge(center_x: f32, radius: f32, right: f32) -> f32 {
    center_x.min(right - radius)
}
