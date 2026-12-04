//! One bubble's dressing, its sectors and the settings preview that must draw
//! it exactly as the chart does.

use super::bubble::{
    BubbleMark, SPHERE_LIGHT_OFFSET, SphereShading, add_sector, add_shaded_sector, bubble,
    bubble_radius, inside_right_edge, sphere_core_color, sphere_edge_color, sphere_segments,
};
use super::bubble_support::bookmap_colors;
use super::preview::{PreviewBubble, preview_bubble};
use quantick_appearance::PremultipliedRgba;
use quantick_appearance::color::RgbaExt as _;
use quantick_appearance::scene::{Ink, Mesh, ScenePrim};
use quantick_engine::Side;
use quantick_orderflow::config::DEFAULT_READABLE_MIN_RADIUS;
use quantick_orderflow::config::painting::{
    PIE_START_ANGLE, PREVIEW_LARGE_PRINT_SIZE, PREVIEW_MATCHED_FRACTION,
};
use quantick_orderflow::{BubbleRenderMode, BubbleStyle, ConsumptionMark, side_offset_y};

fn luminance(color: PremultipliedRgba) -> f32 {
    0.2126 * f32::from(color.r()) + 0.7152 * f32::from(color.g()) + 0.0722 * f32::from(color.b())
}

fn drawn(
    mark: BubbleMark,
    bubbles: &BubbleStyle,
    colors: &super::bubble::BubbleColors,
) -> Vec<ScenePrim> {
    let mut prims = vec![];
    bubble(&mut prims, mark, bubbles, colors);
    prims
}

fn count(prims: &[ScenePrim], is: impl Fn(&ScenePrim) -> bool) -> usize {
    prims.iter().filter(|prim| is(prim)).count()
}

fn is_circle(prim: &ScenePrim) -> bool {
    matches!(prim, ScenePrim::Circle(..))
}

fn is_mesh(prim: &ScenePrim) -> bool {
    matches!(prim, ScenePrim::Mesh(_))
}

fn is_segment(prim: &ScenePrim) -> bool {
    matches!(prim, ScenePrim::Segment(..))
}

/// Every colour a mesh or a filled circle of `prims` carries.
fn fills(prims: &[ScenePrim]) -> Vec<PremultipliedRgba> {
    let mut fills = vec![];
    for prim in prims {
        match prim {
            ScenePrim::Mesh(mesh) => fills.extend(mesh.vertices.iter().map(|vertex| vertex.1)),
            ScenePrim::Circle(_, _, Ink::Rgba(color)) => fills.push(*color),
            _ => {}
        }
    }
    fills
}

fn buy_mark(center: [f32; 2], radius: f32, size: f32) -> BubbleMark {
    BubbleMark {
        center,
        radius,
        side: Side::Buy,
        size,
        matched: None,
        buy_share: 1.0,
        folded: 0,
    }
}

/// The shipped presets tune `detail_min_radius` down to buy sphere shading
/// on small prints — "dense tape btc" (the default open) sets it *below*
/// `min_radius`. Anchoring the readability floor there made both the dust
/// merge and the hollow ring inert on exactly the look the project opens
/// with, which is the regression this guards.
#[test]
fn a_low_detail_radius_does_not_disarm_the_readability_floor() {
    let dense_tape_btc = BubbleStyle {
        min_radius: 2.2,
        max_radius: 14.0,
        detail_min_radius: 2.0,
        // Opt in explicitly: the ring is off by default now, and this test
        // is about the readability floor still arming it when the dressing
        // radius is set below the minimum.
        hollow_small_buys: true,
        ..BubbleStyle::default()
    };
    assert!(dense_tape_btc.detail_min_radius < dense_tape_btc.min_radius);
    assert!(
        dense_tape_btc
            .dust_quantity(rust_decimal::Decimal::from(400))
            .is_some(),
        "prints must still be foldable when the dressing radius is low"
    );

    let colors = bookmap_colors(&dense_tape_btc);
    let mark = buy_mark([40.0, 40.0], dense_tape_btc.min_radius, 0.02);
    let solid = BubbleStyle {
        hollow_small_buys: false,
        ..dense_tape_btc.clone()
    };
    assert_ne!(
        drawn(mark, &dense_tape_btc, &colors),
        drawn(mark, &solid, &colors),
        "the ring must still fire when the dressing radius is below the minimum"
    );
}

/// A tape dot still forming sits at its window's centre, which can be less
/// than a radius from the tape's right edge: it slides left just enough to be
/// drawn whole instead of being cut by the edge. A dot already inside is
/// left where it is.
#[test]
fn a_forming_dot_at_the_live_edge_is_drawn_whole() {
    assert_eq!(inside_right_edge(995.0, 8.0, 1_000.0), 992.0);
    assert_eq!(inside_right_edge(1_003.0, 8.0, 1_000.0), 992.0);
    assert_eq!(inside_right_edge(900.0, 8.0, 1_000.0), 900.0);
}

/// The cheap-dot path is the fps contract on a dense tape: below the
/// dressing radius a solid print stays exactly one filled circle — no
/// halo, no rim, and no separator ring may sneak onto it.
#[test]
fn a_cheap_dot_stays_a_single_circle() {
    let bubbles = BubbleStyle {
        min_radius: 2.0,
        detail_min_radius: 6.0,
        hollow_small_buys: false,
        ..BubbleStyle::default()
    };
    let colors = bookmap_colors(&bubbles);
    let mark = BubbleMark {
        side: Side::Sell,
        buy_share: 0.0,
        ..buy_mark([50.0, 50.0], 3.0, 0.1)
    };
    let prims = drawn(mark, &bubbles, &colors);
    assert_eq!(
        prims.len(),
        1,
        "a cheap dot must stay one circle: {prims:?}"
    );
    assert!(is_circle(&prims[0]), "{prims:?}");
}

/// The preview is the instrument the user tunes the sliders against, so it
/// must not render its own approximation. Both paths go through `bubble`;
/// with the trail off (the one mark the chart batches separately) they must
/// emit identical prims, flat and sphere alike.
#[test]
fn the_preview_draws_a_bubble_exactly_the_way_the_chart_does() {
    for mode in [BubbleRenderMode::Flat, BubbleRenderMode::Sphere] {
        let bubbles = BubbleStyle {
            render_mode: mode,
            trail_length: 0.0,
            ..BubbleStyle::default()
        };
        let colors = bookmap_colors(&bubbles);
        let at = [120.0, 80.0];
        let radius = bubble_radius(
            PREVIEW_LARGE_PRINT_SIZE,
            bubbles.min_radius,
            bubbles.max_radius,
        );
        let offset = side_offset_y(Side::Buy, bubbles.side_offset, false);
        let live = drawn(
            BubbleMark {
                matched: Some(PREVIEW_MATCHED_FRACTION),
                ..buy_mark([at[0], at[1] + offset], radius, PREVIEW_LARGE_PRINT_SIZE)
            },
            &bubbles,
            &colors,
        );
        let mut preview = vec![];
        let print = PreviewBubble {
            center: at,
            size: PREVIEW_LARGE_PRINT_SIZE,
            side: Side::Buy,
            linked_reduction: true,
            buy_share: 1.0,
        };
        preview_bubble(&mut preview, print, f32::INFINITY, &bubbles, &colors);
        assert!(
            live.iter().any(is_circle),
            "the sample must actually draw a bubble: {live:?}"
        );
        assert_eq!(
            live.iter().any(is_mesh),
            mode == BubbleRenderMode::Sphere,
            "{mode:?}"
        );
        assert_eq!(live, preview, "{mode:?}");
    }
}

#[test]
fn sphere_colours_brighten_the_core_and_darken_the_rim() {
    let color = PremultipliedRgba::from_rgb(40, 200, 120);
    assert!(luminance(sphere_core_color(color, 0.35)) > luminance(color));
    assert!(luminance(sphere_edge_color(color, 0.55)) < luminance(color));
    // Zero strength is the identity, so "sphere with no shading" degrades
    // honestly into the flat colour instead of some third look.
    assert_eq!(sphere_core_color(color, 0.0), color);
    assert_eq!(sphere_edge_color(color, 0.0), color);
    assert_eq!(
        sphere_edge_color(color, 1.0),
        PremultipliedRgba::from_rgb(0, 0, 0)
    );
}

fn distance([x0, y0]: [f32; 2], [x1, y1]: [f32; 2]) -> f32 {
    (x0 - x1).hypot(y0 - y1)
}

#[test]
fn a_sphere_disc_is_a_bounded_two_ring_fan() {
    let mut mesh = Mesh::default();
    let center = [50.0, 50.0];
    let radius = 10.0;
    let full = std::f32::consts::TAU;
    let shading = SphereShading {
        core: PremultipliedRgba::from_rgb(255, 255, 255),
        body: PremultipliedRgba::from_rgb(128, 128, 128),
        edge: PremultipliedRgba::from_rgb(0, 0, 0),
    };
    add_shaded_sector(&mut mesh, center, radius, 0.0, full, shading);
    let segments = sphere_segments(radius);
    // One vertex more per ring than the wrapping fan needed: an arc has two
    // ends, and a whole circle is the arc whose ends coincide.
    assert_eq!(mesh.vertices.len(), 1 + 2 * (segments + 1));
    assert_eq!(mesh.indices.len(), segments * 9);
    for (point, _) in &mesh.vertices {
        assert!(
            distance(*point, center) <= radius + 0.001,
            "shading must stay inside the bubble: {point:?}"
        );
    }

    // Degenerate geometry appends nothing rather than poisoning the mesh.
    let before = mesh.vertices.len();
    for (center, radius, sweep) in [
        ([f32::NAN, 0.0], radius, full),
        (center, 0.0, full),
        (center, radius, 0.0),
        (center, radius, f32::NAN),
    ] {
        add_shaded_sector(&mut mesh, center, radius, 0.0, sweep, shading);
    }
    assert_eq!(mesh.vertices.len(), before);
}

/// A pie is two wedges, and each one stays a wedge: bounded by the radius,
/// anchored on the shared centre, and cheaper than a whole disc.
#[test]
fn a_sector_covers_only_its_own_slice() {
    let center = [50.0, 50.0];
    let radius = 12.0;
    let shading = SphereShading::flat(PremultipliedRgba::from_rgb(128, 128, 128));
    let mut quarter = Mesh::default();
    let angle = std::f32::consts::FRAC_PI_2;
    add_shaded_sector(
        &mut quarter,
        center,
        radius,
        PIE_START_ANGLE,
        angle,
        shading,
    );
    let mut whole = Mesh::default();
    let tau = std::f32::consts::TAU;
    add_shaded_sector(&mut whole, center, radius, PIE_START_ANGLE, tau, shading);
    assert!(quarter.vertices.len() < whole.vertices.len());
    // Straight up and to the right of centre: the quarter starting at
    // twelve o'clock sweeps clockwise into exactly that quadrant.
    assert!(
        quarter.vertices.iter().all(|([x, y], _)| *x
            >= center[0] - radius * SPHERE_LIGHT_OFFSET - 0.001
            && *y <= center[1] + 0.001),
        "a quarter must not paint the other three: {:?}",
        quarter.vertices
    );
}

fn area(mesh: &Mesh) -> f32 {
    mesh.indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|triangle| {
            let [ax, ay] = mesh.vertices[triangle[0] as usize].0;
            let [bx, by] = mesh.vertices[triangle[1] as usize].0;
            let [cx, cy] = mesh.vertices[triangle[2] as usize].0;
            (((bx - ax) * (cy - ay)) - ((by - ay) * (cx - ax))).abs() * 0.5
        })
        .sum()
}

#[test]
fn centered_flow_pies_preserve_half_and_quarter_areas_at_every_orientation() {
    let center = [30.0, 40.0];
    let green = PremultipliedRgba::from_rgb(0, 255, 0);
    let shading = SphereShading::flat(green);
    for radius in [0.5, 3.5, 7.0, 12.0] {
        for start in [
            0.0,
            PIE_START_ANGLE,
            std::f32::consts::FRAC_PI_4,
            std::f32::consts::PI,
        ] {
            for share in [0.25, 0.5, 0.75] {
                let sweep = share * std::f32::consts::TAU;
                let mut buy = Mesh::default();
                let mut sell = Mesh::default();
                add_sector(&mut buy, center, radius, start, sweep, shading, 0.0);
                let rest = std::f32::consts::TAU - sweep;
                add_sector(&mut sell, center, radius, start + sweep, rest, shading, 0.0);
                assert_eq!(buy.vertices[0].0, center);
                assert_eq!(sell.vertices[0].0, center);
                let actual = area(&buy) / (area(&buy) + area(&sell));
                assert!(
                    (actual - share).abs() < 0.002,
                    "radius={radius}, start={start}, share={share}, painted={actual}"
                );
                assert!(
                    buy.vertices
                        .iter()
                        .chain(&sell.vertices)
                        .all(|(point, color)| {
                            *color == green && distance(*point, center) <= radius + 0.0001
                        })
                );
            }
        }
    }
}

#[test]
fn the_crown_replaces_the_front_and_leaves_the_disc_alone() {
    let bubbles = BubbleStyle::default();
    assert_eq!(bubbles.consumption_mark, ConsumptionMark::Crown);
    let colors = bookmap_colors(&bubbles);
    let mark = BubbleMark {
        matched: Some(0.7),
        ..buy_mark([60.0, 60.0], 10.0, 0.6)
    };
    let marked = |consumption_mark| BubbleStyle {
        consumption_mark,
        ..bubbles.clone()
    };
    let crowned = drawn(mark, &bubbles, &colors);
    let fronted = drawn(mark, &marked(ConsumptionMark::Front), &colors);
    assert_ne!(crowned, fronted, "the mark must change what is painted");
    assert!(
        fronted.iter().any(is_segment),
        "the front is still the line it always was: {fronted:?}"
    );
    assert!(
        !crowned.iter().any(is_segment),
        "the crown draws no line through the bubble: {crowned:?}"
    );

    // A print that ate nothing wears no crown at all.
    let untouched = drawn(
        BubbleMark {
            matched: None,
            ..mark
        },
        &bubbles,
        &colors,
    );
    assert!(untouched.len() < crowned.len());

    // The third variant is a port, not a placeholder: asking for no mark
    // must paint exactly what a print that ate nothing paints, so the
    // consumption signal can be switched off without also changing the
    // disc. Without this the arm is only reachable through the panel.
    let silent = drawn(mark, &marked(ConsumptionMark::None), &colors);
    assert_eq!(
        silent, untouched,
        "ConsumptionMark::None must leave the bubble exactly as it was"
    );
}

#[test]
fn sphere_mode_swaps_the_flat_fill_for_a_shaded_mesh() {
    let mark = buy_mark([120.0, 80.0], 12.0, 0.8);
    // Both modes are named explicitly: the shipped default is the sphere
    // now, and a test comparing the two must not depend on which one that
    // happens to be.
    let styled = |render_mode| BubbleStyle {
        render_mode,
        ..BubbleStyle::default()
    };
    let flat_style = styled(BubbleRenderMode::Flat);
    let sphere_style = styled(BubbleRenderMode::Sphere);
    let colors = bookmap_colors(&flat_style);

    let flat = drawn(mark, &flat_style, &colors);
    let sphere = drawn(mark, &sphere_style, &colors);
    assert_ne!(flat, sphere, "the mode must change what is painted");
    assert!(
        sphere.iter().any(is_mesh),
        "sphere mode paints a vertex-shaded mesh: {sphere:?}"
    );

    // Below the detail floor both modes paint the same cheap dot, keeping
    // the tessellation budget flat on a fast tape.
    let dot = BubbleMark {
        radius: flat_style.detail_min_radius - 1.0,
        ..mark
    };
    assert_eq!(
        drawn(dot, &flat_style, &colors),
        drawn(dot, &sphere_style, &colors)
    );
}

#[test]
fn hollow_small_buys_opens_the_dot_and_leaves_dressed_bubbles_alone() {
    // The ring is off by default now; this test is about the knob still
    // doing what it says for anyone who turns it back on.
    let hollow = BubbleStyle {
        trail_length: 0.0,
        hollow_small_buys: true,
        ..BubbleStyle::default()
    };
    let solid = BubbleStyle {
        hollow_small_buys: false,
        ..hollow.clone()
    };
    let colors = bookmap_colors(&hollow);
    let mark = |radius| buy_mark([40.0, 40.0], radius, 0.05);

    // Below the readability floor — where colour alone stops working —
    // the setting must change what is painted.
    let small = hollow.min_radius;
    assert!(small < hollow.readable_min_radius);
    assert_ne!(
        drawn(mark(small), &hollow, &colors),
        drawn(mark(small), &solid, &colors),
        "a buy below the floor must not paint the same with the ring off"
    );

    // Above it the setting must change nothing: at that size the fill and
    // its sphere shading already say which side the bubble is.
    let big = hollow.readable_min_radius + 1.0;
    assert_eq!(
        drawn(mark(big), &hollow, &colors),
        drawn(mark(big), &solid, &colors),
        "a buy above the floor must be untouched by the ring setting"
    );
}

/// A two-sided bubble is a pie: both side colours on one mark, and the
/// proportion is what the sectors carry. Where a pie cannot be read the
/// mark falls back to exactly the dot it has always been.
#[test]
fn a_two_sided_bubble_draws_both_sides_and_a_small_one_falls_back() {
    let bubbles = BubbleStyle {
        min_radius: 2.0,
        max_radius: 20.0,
        detail_min_radius: 6.0,
        hollow_small_buys: false,
        render_mode: BubbleRenderMode::Flat,
        ..BubbleStyle::default()
    };
    let colors = bookmap_colors(&bubbles);
    let mark = |radius: f32, buy_share: f32| BubbleMark {
        buy_share,
        ..buy_mark([60.0, 60.0], radius, 0.6)
    };
    // Compared after the fill alpha, which is what actually lands in the
    // mesh vertices.
    let faded = |color: PremultipliedRgba| color.gamma_multiply(bubbles.opacity);

    // A dressed pie paints both colours into one mesh.
    let pie = drawn(mark(12.0, 0.4), &bubbles, &colors);
    assert!(pie.iter().any(is_mesh), "a pie is a mesh: {pie:?}");
    let inked = fills(&pie);
    assert!(
        inked.contains(&faded(colors.buy)) && inked.contains(&faded(colors.sell)),
        "both sides must be inked: {pie:?}"
    );

    // A single-sided bubble is untouched by the pie path: it still takes
    // the cheap flat circle it always did.
    let solid = drawn(mark(12.0, 1.0), &bubbles, &colors);
    assert!(!solid.iter().any(is_mesh), "a plain bubble stays flat");
    assert!(!fills(&solid).contains(&faded(colors.sell)));

    // Below the dressing radius the pie is unreadable, so the mark returns
    // to one dot in the dominant side's colour.
    let dot = drawn(
        mark(bubbles.detail_min_radius - 1.0, 0.4),
        &bubbles,
        &colors,
    );
    assert_eq!(
        count(&dot, is_circle),
        1,
        "a mixed dot must stay one circle"
    );
    assert!(!fills(&dot).contains(&faded(colors.sell)));
}

/// The presets the user actually runs push the dressing radius *below* the
/// minimum to buy sphere shading on small bubbles, which makes every mark
/// "dressed". The pie must not ride in on that: it needs the dedicated
/// readability floor too, or a summarized bar turns into a rash of
/// two-tone specks nobody can read a proportion from.
#[test]
fn a_pie_needs_the_readability_floor_on_the_shipped_presets() {
    // "dense tape btc" — the project's default open — as shipped.
    let dense_tape_btc = BubbleStyle {
        min_radius: 2.2,
        max_radius: 14.0,
        detail_min_radius: 2.0,
        readable_min_radius: DEFAULT_READABLE_MIN_RADIUS,
        hollow_small_buys: true,
        render_mode: BubbleRenderMode::Sphere,
        ..BubbleStyle::default()
    };
    assert!(dense_tape_btc.detail_min_radius < dense_tape_btc.min_radius);
    let colors = bookmap_colors(&dense_tape_btc);
    let mark = |radius: f32| BubbleMark {
        buy_share: 0.5,
        ..buy_mark([60.0, 60.0], radius, 0.5)
    };
    let sell_ink = colors.sell.gamma_multiply(dense_tape_btc.opacity);

    // At the smallest drawn radius every bubble is "dressed" here, and the
    // mark must still be one speck of one colour.
    let speck = drawn(mark(dense_tape_btc.min_radius), &dense_tape_btc, &colors);
    assert!(
        !fills(&speck).contains(&sell_ink),
        "a speck must not try to be a pie: {speck:?}"
    );

    // Past the readability floor the proportion is worth drawing.
    let radius = dense_tape_btc.readable_min_radius + 1.0;
    let readable = drawn(mark(radius), &dense_tape_btc, &colors);
    assert!(
        fills(&readable).contains(&sell_ink),
        "a readable pie: {readable:?}"
    );
}

/// A folded bubble does not look like a print.
///
/// The budget merges marks instead of discarding them, so nothing a trader
/// needs is ever missing — but a merged bubble carries a quantity that
/// never crossed the tape at once. Sizing a position off it as if it had
/// is the exact harm the fold was introduced to avoid, so the two must be
/// distinguishable on the canvas and not only in a settings panel.
#[test]
fn a_folded_bubble_wears_a_ring_a_print_does_not() {
    let bubbles = BubbleStyle::default();
    let colors = bookmap_colors(&bubbles);
    let mark = buy_mark([40.0, 40.0], 10.0, 0.5);
    let print = drawn(mark, &bubbles, &colors);
    let fold = drawn(BubbleMark { folded: 4, ..mark }, &bubbles, &colors);
    assert_ne!(
        print, fold,
        "a fold of four marks painted exactly what one print paints"
    );
    assert!(
        fold.len() > print.len(),
        "the fold has to add ink, not swap it"
    );
    // The count itself is the label's business (`⊕4` against a cluster's
    // `×4`); what `bubble` owes is the ring, which is what the dots too
    // small for text have to rely on.

    // At dot size the count will not fit, and the ring alone has to carry
    // the statement — the part a trader must not miss is "more than one".
    let dot = BubbleMark {
        radius: 3.0,
        ..mark
    };
    assert_ne!(
        drawn(dot, &bubbles, &colors),
        drawn(BubbleMark { folded: 2, ..dot }, &bubbles, &colors),
        "a folded dot is indistinguishable from a single print"
    );
}

#[test]
fn flat_centered_sectors_use_one_fan_without_changing_the_outer_arc() {
    let center = [30.0, 40.0];
    let gray = PremultipliedRgba::from_rgb(128, 128, 128);
    let shading = SphereShading::flat(gray);
    for radius in [0.1, 0.5, 3.5, 7.0, 12.0, 120.0] {
        for share in [0.001, 0.01, 0.25, 0.5, 0.75, 1.0] {
            let sweep = share * std::f32::consts::TAU;
            let full = sphere_segments(radius).next_multiple_of(4);
            let segments = ((full as f32 * share).round() as usize).max(2);
            let mut flat = Mesh::default();
            add_sector(
                &mut flat,
                center,
                radius,
                PIE_START_ANGLE,
                sweep,
                shading,
                0.0,
            );
            assert_eq!(flat.vertices.len(), segments + 2);
            assert_eq!(flat.indices.len(), segments * 3);
            assert_eq!(flat.vertices[0].0, center);
            for (index, (point, color)) in flat.vertices[1..].iter().enumerate() {
                let angle = PIE_START_ANGLE + sweep * (index as f32 / segments as f32);
                assert_eq!(
                    *point,
                    [
                        center[0] + angle.cos() * radius,
                        center[1] + angle.sin() * radius
                    ]
                );
                assert_eq!(*color, gray);
            }
            let mut native = Mesh::default();
            let lit = SPHERE_LIGHT_OFFSET;
            add_sector(
                &mut native,
                center,
                radius,
                PIE_START_ANGLE,
                sweep,
                shading,
                lit,
            );
            let native_segments = ((sphere_segments(radius) as f32 * share).ceil() as usize).max(2);
            assert_eq!(native.vertices.len(), 2 * native_segments + 3);
            assert_eq!(native.indices.len(), native_segments * 9);
        }
    }
}
