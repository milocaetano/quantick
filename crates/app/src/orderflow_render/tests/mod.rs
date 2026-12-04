// The `orderflow_render.rs` unit tests, moved out of the file so a session
// opening the renderer no longer reads 1,878 lines of tests it did not ask
// for.
//
// They stay a child module of `crate::orderflow_render` rather than moving to an
// integration test: a child sees its ancestor's private items and, through
// `use super::*`, the root's own. The renderer has since been split into
// sibling modules, and an item a test names in one of them is `pub(super)`
// so this sidecar can still reach it - `bubbles::sphere_segments`,
// `heatmap::gap_marks` and their like have no
// production caller outside their own file and carry that visibility for
// these tests alone. The five glob imports below are how the sidecar sees
// them; nothing here is `pub(crate)` or wider.

use super::bubbles::*;
use super::constants::*;
use super::layout::*;
use super::preview::*;
use super::*;
use crate::viewport::Viewport;
use quantick_engine::Side;
use quantick_orderflow::{
    AggressionPrimitive, BubbleRenderMode, BubbleStyle, ConsumptionMark, HeatmapProjection,
    LiveLaneStyle, side_offset_y,
};
use rust_decimal::Decimal;

fn luminance(rgb: [u8; 3]) -> f32 {
    0.2126 * f32::from(rgb[0]) + 0.7152 * f32::from(rgb[1]) + 0.0722 * f32::from(rgb[2])
}

mod dot_radii_tests;
mod tape_only_tests;
mod tape_path_tests;
mod tape_price_tests;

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

    let colors = bubble_colors(
        &super::palette_for_theme(HeatmapTheme::Bookmap),
        &dense_tape_btc,
    );
    let mark = BubbleMark {
        center: egui::pos2(40.0, 40.0),
        radius: dense_tape_btc.min_radius,
        side: Side::Buy,
        size: 0.02,
        matched: None,
        buy_share: 1.0,
        folded: 0,
    };
    let solid = BubbleStyle {
        hollow_small_buys: false,
        ..dense_tape_btc.clone()
    };
    assert_ne!(
        painted(|painter| draw_bubble(painter, mark, &dense_tape_btc, &colors)),
        painted(|painter| draw_bubble(painter, mark, &solid, &colors)),
        "the ring must still fire when the dressing radius is below the minimum"
    );
}

/// Paint through `draw` off-screen and return the shapes it emitted.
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

fn painted(draw: impl Fn(&egui::Painter)) -> String {
    let ctx = egui::Context::default();
    let output = ctx.run(egui::RawInput::default(), |ctx| {
        draw(&ctx.layer_painter(egui::LayerId::background()));
    });
    format!("{:?}", output.shapes)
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
    let colors = bubble_colors(&super::palette_for_theme(HeatmapTheme::Bookmap), &bubbles);
    let shapes = painted(|painter| {
        draw_bubble(
            painter,
            BubbleMark {
                center: egui::pos2(50.0, 50.0),
                radius: 3.0,
                side: Side::Sell,
                size: 0.1,
                matched: None,
                buy_share: 0.0,
                folded: 0,
            },
            &bubbles,
            &colors,
        )
    });
    assert_eq!(
        shapes.matches("CircleShape").count(),
        1,
        "a cheap dot must stay one circle: {shapes}"
    );
}

#[test]
fn the_preview_draws_a_bubble_exactly_the_way_the_chart_does() {
    // The preview is the instrument the user tunes the sliders against, so
    // it must not render its own approximation. Both paths go through
    // draw_bubble; with the trail off (the one mark the chart batches
    // separately) they must emit identical shapes.
    let bubbles = BubbleStyle {
        trail_length: 0.0,
        ..BubbleStyle::default()
    };
    let colors = bubble_colors(&super::palette_for_theme(HeatmapTheme::Bookmap), &bubbles);
    let at = egui::pos2(120.0, 80.0);
    let radius = bubble_radius(
        PREVIEW_LARGE_PRINT_SIZE,
        bubbles.min_radius,
        bubbles.max_radius,
    );

    let live = painted(|painter| {
        draw_bubble(
            painter,
            BubbleMark {
                center: at + egui::vec2(0.0, side_offset_y(Side::Buy, bubbles.side_offset, false)),
                radius,
                side: Side::Buy,
                size: PREVIEW_LARGE_PRINT_SIZE,
                matched: Some(PREVIEW_MATCHED_FRACTION),
                buy_share: 1.0,
                folded: 0,
            },
            &bubbles,
            &colors,
        );
    });
    let preview = painted(|painter| {
        draw_preview_bubble(
            painter,
            PreviewBubble {
                center: at,
                size: PREVIEW_LARGE_PRINT_SIZE,
                side: Side::Buy,
                linked_reduction: true,
                buy_share: 1.0,
            },
            f32::INFINITY,
            &bubbles,
            &colors,
        );
    });
    assert!(
        live.contains("Circle"),
        "the sample must actually draw a bubble: {live}"
    );
    assert_eq!(live, preview);
}

#[test]
fn sphere_colours_brighten_the_core_and_darken_the_rim() {
    let color = egui::Color32::from_rgb(40, 200, 120);
    let rgb = |c: egui::Color32| [c.r(), c.g(), c.b()];
    assert!(luminance(rgb(sphere_core_color(color, 0.35))) > luminance(rgb(color)));
    assert!(luminance(rgb(sphere_edge_color(color, 0.55))) < luminance(rgb(color)));
    // Zero strength is the identity, so "sphere with no shading" degrades
    // honestly into the flat colour instead of some third look.
    assert_eq!(sphere_core_color(color, 0.0), color);
    assert_eq!(sphere_edge_color(color, 0.0), color);
    assert_eq!(sphere_edge_color(color, 1.0), egui::Color32::BLACK);
}

#[test]
fn a_sphere_disc_is_a_bounded_two_ring_fan() {
    let mut mesh = egui::Mesh::default();
    let center = egui::pos2(50.0, 50.0);
    let radius = 10.0;
    let full = std::f32::consts::TAU;
    let shading = SphereShading {
        core: egui::Color32::WHITE,
        body: egui::Color32::GRAY,
        edge: egui::Color32::BLACK,
    };
    add_shaded_sector(&mut mesh, center, radius, 0.0, full, shading);
    let segments = sphere_segments(radius);
    // One vertex more per ring than the wrapping fan needed: an arc has two
    // ends, and a whole circle is the arc whose ends coincide.
    assert_eq!(mesh.vertices.len(), 1 + 2 * (segments + 1));
    assert_eq!(mesh.indices.len(), segments * 9);
    for vertex in &mesh.vertices {
        assert!(
            (vertex.pos - center).length() <= radius + 0.001,
            "shading must stay inside the bubble: {:?}",
            vertex.pos
        );
    }

    // Degenerate geometry appends nothing rather than poisoning the mesh.
    let before = mesh.vertices.len();
    for (center, radius, sweep) in [
        (egui::pos2(f32::NAN, 0.0), radius, full),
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
    let center = egui::pos2(50.0, 50.0);
    let radius = 12.0;
    let shading = SphereShading::flat(egui::Color32::GRAY);
    let mut quarter = egui::Mesh::default();
    add_shaded_sector(
        &mut quarter,
        center,
        radius,
        PIE_START_ANGLE,
        std::f32::consts::FRAC_PI_2,
        shading,
    );
    let mut whole = egui::Mesh::default();
    add_shaded_sector(
        &mut whole,
        center,
        radius,
        PIE_START_ANGLE,
        std::f32::consts::TAU,
        shading,
    );
    assert!(quarter.vertices.len() < whole.vertices.len());
    // Straight up and to the right of centre: the quarter starting at
    // twelve o'clock sweeps clockwise into exactly that quadrant.
    assert!(
        quarter.vertices.iter().all(|vertex| vertex.pos.x
            >= center.x - radius * SPHERE_LIGHT_OFFSET - 0.001
            && vertex.pos.y <= center.y + 0.001),
        "a quarter must not paint the other three: {:?}",
        quarter.vertices.iter().map(|v| v.pos).collect::<Vec<_>>()
    );
}

#[test]
fn centered_flow_pies_preserve_half_and_quarter_areas_at_every_orientation() {
    fn area(mesh: &egui::Mesh) -> f32 {
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| {
                let a = mesh.vertices[triangle[0] as usize].pos;
                let b = mesh.vertices[triangle[1] as usize].pos - a;
                let c = mesh.vertices[triangle[2] as usize].pos - a;
                (b.x * c.y - b.y * c.x).abs() * 0.5
            })
            .sum()
    }
    let center = egui::pos2(30.0, 40.0);
    let shading = SphereShading::flat(egui::Color32::GREEN);
    for radius in [0.5, 3.5, 7.0, 12.0] {
        for start in [
            0.0,
            PIE_START_ANGLE,
            std::f32::consts::FRAC_PI_4,
            std::f32::consts::PI,
        ] {
            for share in [0.25, 0.5, 0.75] {
                let sweep = share * std::f32::consts::TAU;
                let mut buy = egui::Mesh::default();
                let mut sell = egui::Mesh::default();
                add_sector(&mut buy, center, radius, start, sweep, shading, 0.0);
                add_sector(
                    &mut sell,
                    center,
                    radius,
                    start + sweep,
                    std::f32::consts::TAU - sweep,
                    shading,
                    0.0,
                );
                assert_eq!(buy.vertices[0].pos, center);
                assert_eq!(sell.vertices[0].pos, center);
                let actual = area(&buy) / (area(&buy) + area(&sell));
                assert!(
                    (actual - share).abs() < 0.002,
                    "radius={radius}, start={start}, share={share}, painted={actual}"
                );
                assert!(buy.vertices.iter().chain(&sell.vertices).all(|vertex| {
                    vertex.color == egui::Color32::GREEN
                        && (vertex.pos - center).length() <= radius + 0.0001
                }));
            }
        }
    }
}

#[test]
fn the_crown_replaces_the_front_and_leaves_the_disc_alone() {
    let bubbles = BubbleStyle::default();
    assert_eq!(bubbles.consumption_mark, ConsumptionMark::Crown);
    let colors = bubble_colors(&super::palette_for_theme(HeatmapTheme::Bookmap), &bubbles);
    let mark = BubbleMark {
        center: egui::pos2(60.0, 60.0),
        radius: 10.0,
        side: Side::Buy,
        size: 0.6,
        matched: Some(0.7),
        buy_share: 1.0,
        folded: 0,
    };
    let crowned = painted(|painter| draw_bubble(painter, mark, &bubbles, &colors));
    let fronted = painted(|painter| {
        draw_bubble(
            painter,
            mark,
            &BubbleStyle {
                consumption_mark: ConsumptionMark::Front,
                ..bubbles.clone()
            },
            &colors,
        )
    });
    assert_ne!(crowned, fronted, "the mark must change what is painted");
    assert!(
        fronted.contains("LineSegment"),
        "the front is still the line it always was: {fronted}"
    );
    assert!(
        !crowned.contains("LineSegment"),
        "the crown draws no line through the bubble: {crowned}"
    );

    // A print that ate nothing wears no crown at all.
    let untouched = painted(|painter| {
        draw_bubble(
            painter,
            BubbleMark {
                matched: None,
                ..mark
            },
            &bubbles,
            &colors,
        )
    });
    assert!(untouched.len() < crowned.len());

    // The third variant is a port, not a placeholder: asking for no mark
    // must paint exactly what a print that ate nothing paints, so the
    // consumption signal can be switched off without also changing the
    // disc. Without this the arm is only reachable through the panel.
    let silent = painted(|painter| {
        draw_bubble(
            painter,
            mark,
            &BubbleStyle {
                consumption_mark: ConsumptionMark::None,
                ..bubbles.clone()
            },
            &colors,
        )
    });
    assert_eq!(
        silent, untouched,
        "ConsumptionMark::None must leave the bubble exactly as it was"
    );
}

#[test]
fn sphere_mode_swaps_the_flat_fill_for_a_shaded_mesh() {
    let mark = BubbleMark {
        center: egui::pos2(120.0, 80.0),
        radius: 12.0,
        side: Side::Buy,
        size: 0.8,
        matched: None,
        buy_share: 1.0,
        folded: 0,
    };
    let palette = super::palette_for_theme(HeatmapTheme::Bookmap);
    // Both modes are named explicitly: the shipped default is the sphere
    // now, and a test comparing the two must not depend on which one that
    // happens to be.
    let flat_style = BubbleStyle {
        render_mode: BubbleRenderMode::Flat,
        ..BubbleStyle::default()
    };
    let sphere_style = BubbleStyle {
        render_mode: BubbleRenderMode::Sphere,
        ..BubbleStyle::default()
    };
    let colors = bubble_colors(&palette, &flat_style);

    let flat = painted(|painter| draw_bubble(painter, mark, &flat_style, &colors));
    let sphere = painted(|painter| draw_bubble(painter, mark, &sphere_style, &colors));
    assert_ne!(flat, sphere, "the mode must change what is painted");
    assert!(
        sphere.contains("Mesh"),
        "sphere mode paints a vertex-shaded mesh: {sphere}"
    );

    // Below the detail floor both modes paint the same cheap dot, keeping
    // the tessellation budget flat on a fast tape.
    let dot = BubbleMark {
        radius: flat_style.detail_min_radius - 1.0,
        ..mark
    };
    let flat_dot = painted(|painter| draw_bubble(painter, dot, &flat_style, &colors));
    let sphere_dot = painted(|painter| draw_bubble(painter, dot, &sphere_style, &colors));
    assert_eq!(flat_dot, sphere_dot);
}

#[test]
fn the_preview_draws_a_sphere_bubble_exactly_the_way_the_chart_does() {
    // Same contract as the flat parity test: the preview must not render
    // its own approximation of the sphere look.
    let bubbles = BubbleStyle {
        render_mode: BubbleRenderMode::Sphere,
        trail_length: 0.0,
        ..BubbleStyle::default()
    };
    let colors = bubble_colors(&super::palette_for_theme(HeatmapTheme::Bookmap), &bubbles);
    let at = egui::pos2(120.0, 80.0);
    let radius = bubble_radius(
        PREVIEW_LARGE_PRINT_SIZE,
        bubbles.min_radius,
        bubbles.max_radius,
    );

    let live = painted(|painter| {
        draw_bubble(
            painter,
            BubbleMark {
                center: at + egui::vec2(0.0, side_offset_y(Side::Buy, bubbles.side_offset, false)),
                radius,
                side: Side::Buy,
                size: PREVIEW_LARGE_PRINT_SIZE,
                matched: Some(PREVIEW_MATCHED_FRACTION),
                buy_share: 1.0,
                folded: 0,
            },
            &bubbles,
            &colors,
        );
    });
    let preview = painted(|painter| {
        draw_preview_bubble(
            painter,
            PreviewBubble {
                center: at,
                size: PREVIEW_LARGE_PRINT_SIZE,
                side: Side::Buy,
                linked_reduction: true,
                buy_share: 1.0,
            },
            f32::INFINITY,
            &bubbles,
            &colors,
        );
    });
    assert!(
        live.contains("Mesh"),
        "the sample must shade a sphere: {live}"
    );
    assert_eq!(live, preview);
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
    let colors = bubble_colors(&super::palette_for_theme(HeatmapTheme::Bookmap), &hollow);
    let mark = |radius| BubbleMark {
        center: egui::pos2(40.0, 40.0),
        radius,
        side: Side::Buy,
        size: 0.05,
        matched: None,
        buy_share: 1.0,
        folded: 0,
    };

    // Below the readability floor — where colour alone stops working —
    // the setting must change what is painted.
    let small = hollow.min_radius;
    assert!(small < hollow.readable_min_radius);
    assert_ne!(
        painted(|painter| draw_bubble(painter, mark(small), &hollow, &colors)),
        painted(|painter| draw_bubble(painter, mark(small), &solid, &colors)),
        "a buy below the floor must not paint the same with the ring off"
    );

    // Above it the setting must change nothing: at that size the fill and
    // its sphere shading already say which side the bubble is.
    let big = hollow.readable_min_radius + 1.0;
    assert_eq!(
        painted(|painter| draw_bubble(painter, mark(big), &hollow, &colors)),
        painted(|painter| draw_bubble(painter, mark(big), &solid, &colors)),
        "a buy above the floor must be untouched by the ring setting"
    );
}

/// Orientation flips the price fraction and nothing else: y mirrors
/// around the canvas's middle, x — time — never moves.
#[test]
fn an_inverted_layout_mirrors_normalized_y() {
    let viewport = Viewport::new();
    let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 400.0));
    let layout = ProjectedLayout::new(flow_rect(rect), &viewport, 2, 0, 2, 0.0);
    let flipped = layout.with_inverted(true);
    assert_eq!(layout.y(0.25), 100.0);
    assert_eq!(flipped.y(0.25), 300.0);
    assert_eq!(flipped.x(0.5), layout.x(0.5), "time never turns over");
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
    let colors = bubble_colors(&super::palette_for_theme(HeatmapTheme::Bookmap), &bubbles);
    let mark = |radius: f32, buy_share: f32| BubbleMark {
        center: egui::pos2(60.0, 60.0),
        radius,
        side: Side::Buy,
        size: 0.6,
        matched: None,
        buy_share,
        folded: 0,
    };
    // Compared after the fill alpha, which is what actually lands in the
    // mesh vertices.
    let ink = |color: egui::Color32| format!("{:?}", color.gamma_multiply(bubbles.opacity));

    // A dressed pie paints both colours into one mesh.
    let pie = painted(|painter| draw_bubble(painter, mark(12.0, 0.4), &bubbles, &colors));
    assert!(pie.contains("Mesh"), "a pie is a mesh: {pie}");
    assert!(
        pie.contains(&ink(colors.buy)) && pie.contains(&ink(colors.sell)),
        "both sides must be inked: {pie}"
    );

    // A single-sided bubble is untouched by the pie path: it still takes
    // the cheap flat circle it always did.
    let solid = painted(|painter| draw_bubble(painter, mark(12.0, 1.0), &bubbles, &colors));
    assert!(
        !solid.contains("Mesh"),
        "a plain bubble stays flat: {solid}"
    );
    assert!(!solid.contains(&ink(colors.sell)));

    // Below the dressing radius the pie is unreadable, so the mark returns
    // to one dot in the dominant side's colour.
    let dot = painted(|painter| {
        draw_bubble(
            painter,
            mark(bubbles.detail_min_radius - 1.0, 0.4),
            &bubbles,
            &colors,
        )
    });
    assert_eq!(
        dot.matches("CircleShape").count(),
        1,
        "a mixed dot must stay one circle: {dot}"
    );
    assert!(!dot.contains(&ink(colors.sell)));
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
        readable_min_radius: quantick_orderflow::config::DEFAULT_READABLE_MIN_RADIUS,
        hollow_small_buys: true,
        render_mode: BubbleRenderMode::Sphere,
        ..BubbleStyle::default()
    };
    assert!(dense_tape_btc.detail_min_radius < dense_tape_btc.min_radius);
    let colors = bubble_colors(
        &super::palette_for_theme(HeatmapTheme::Bookmap),
        &dense_tape_btc,
    );
    let mark = |radius: f32| BubbleMark {
        center: egui::pos2(60.0, 60.0),
        radius,
        side: Side::Buy,
        size: 0.5,
        matched: None,
        buy_share: 0.5,
        folded: 0,
    };
    let sell_ink = format!("{:?}", colors.sell.gamma_multiply(dense_tape_btc.opacity));

    // At the smallest drawn radius every bubble is "dressed" here, and the
    // mark must still be one speck of one colour.
    let speck = painted(|painter| {
        draw_bubble(
            painter,
            mark(dense_tape_btc.min_radius),
            &dense_tape_btc,
            &colors,
        )
    });
    assert!(
        !speck.contains(&sell_ink),
        "a speck must not try to be a pie: {speck}"
    );

    // Past the readability floor the proportion is worth drawing.
    let readable = painted(|painter| {
        draw_bubble(
            painter,
            mark(dense_tape_btc.readable_min_radius + 1.0),
            &dense_tape_btc,
            &colors,
        )
    });
    assert!(readable.contains(&sell_ink), "a readable pie: {readable}");
}

/// The lane's radius multiplier has to survive all the way to the circle
/// that gets drawn, and it must touch nothing outside the lane.
#[test]
fn the_lane_scale_reaches_the_bubbles_and_stops_at_the_boundary() {
    let viewport = Viewport::new();
    let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 400.0));
    let layout = ProjectedLayout::new(flow_rect(rect), &viewport, 4, 0, 4, 5.0);
    let style = OrderflowRenderStyle {
        bubbles: BubbleStyle {
            min_radius: 2.0,
            max_radius: 10.0,
            detail_min_radius: 100.0, // cheap dots only: one circle each
            hollow_small_buys: false,
            halo_strength: 0.0,
            trail_length: 0.0,
            show_quantity_labels: false,
            show_trade_count: false,
            ..BubbleStyle::default()
        },
        live_lane: LiveLaneStyle {
            radius_scale: 2.0,
            ..LiveLaneStyle::default()
        },
        ..OrderflowRenderStyle::default()
    };

    let radii = |live: bool| {
        let mut projection = HeatmapProjection::empty(
            true,
            quantick_orderflow::EffectiveGrouping::resolve(
                quantick_orderflow::DisplayGrouping::Native,
                rust_decimal::Decimal::ONE,
                rust_decimal::Decimal::from(100),
            ),
        );
        projection.aggressions.push(AggressionPrimitive {
            agg_id: 1,
            agg_ids: vec![1],
            generation: None,
            side: Side::Buy,
            consumed_side: BookSide::Ask,
            quantity: rust_decimal::Decimal::ONE,
            buy_share: 1.0,
            live,
            price_bucket: rust_decimal::Decimal::ONE,
            price_span: rust_decimal::Decimal::ONE,
            price: rust_decimal::Decimal::ONE,
            trade_count: 1,
            first_timestamp_ms: 0,
            last_timestamp_ms: 0,
            timestamp_quantity: rust_decimal::Decimal::ZERO,
            matched_quantity: rust_decimal::Decimal::ZERO,
            buy_quantity: rust_decimal::Decimal::ONE,
            matched_fraction: 0.0,
            liquidity_event_ids: Vec::new(),
            x: 0.5,
            y: 0.5,
            size: 1.0,
            folded_marks: 0,
        });
        painted(|painter| {
            draw_aggression_bubbles(painter, &RenderContext::new(&projection, layout, &style));
        })
    };

    // At full size the radius is the configured maximum, doubled inside
    // the lane and untouched outside it.
    let history = radii(false);
    let lane = radii(true);
    assert!(
        history.contains("radius: 10.0"),
        "history radius: {history}"
    );
    assert!(lane.contains("radius: 20.0"), "lane radius: {lane}");
}

/// A bubble is a disc: keeping its centre in its pane is not enough, since
/// a fat radius beside the divider still spills across it. Each print is
/// clipped to the pane it belongs to, so the two charts never draw into
/// each other — "os gráficos estão penetrando um no outro".
#[test]
fn a_bubble_beside_the_divider_is_clipped_to_its_own_pane() {
    let viewport = Viewport::new();
    let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 400.0));
    // Three bar slots plus a 300 px lane: the divider lands on x = 700.
    let layout = ProjectedLayout::new(flow_rect(rect), &viewport, 3, 0, 4, 300.0);
    let divider = layout.lane_left_x().expect("a lane has a boundary");
    let style = OrderflowRenderStyle {
        bubbles: BubbleStyle {
            min_radius: 20.0,
            max_radius: 20.0,
            detail_min_radius: 100.0, // cheap dots: one circle per print
            hollow_small_buys: false,
            halo_strength: 0.0,
            trail_length: 0.0,
            show_quantity_labels: false,
            show_trade_count: false,
            ..BubbleStyle::default()
        },
        ..OrderflowRenderStyle::default()
    };

    let clipped = |x: f64, live: bool| {
        let mut projection = HeatmapProjection::empty(
            true,
            quantick_orderflow::EffectiveGrouping::resolve(
                quantick_orderflow::DisplayGrouping::Native,
                rust_decimal::Decimal::ONE,
                rust_decimal::Decimal::from(100),
            ),
        );
        projection.aggressions.push(AggressionPrimitive {
            agg_id: 1,
            agg_ids: vec![1],
            generation: None,
            side: Side::Buy,
            consumed_side: BookSide::Ask,
            quantity: rust_decimal::Decimal::ONE,
            buy_share: 1.0,
            live,
            price_bucket: rust_decimal::Decimal::ONE,
            price_span: rust_decimal::Decimal::ONE,
            price: rust_decimal::Decimal::ONE,
            trade_count: 1,
            first_timestamp_ms: 0,
            last_timestamp_ms: 0,
            timestamp_quantity: rust_decimal::Decimal::ZERO,
            matched_quantity: rust_decimal::Decimal::ZERO,
            buy_quantity: rust_decimal::Decimal::ONE,
            matched_fraction: 0.0,
            liquidity_event_ids: Vec::new(),
            x,
            y: 0.5,
            size: 1.0,
            folded_marks: 0,
        });
        painted(|painter| {
            draw_aggression_bubbles(painter, &RenderContext::new(&projection, layout, &style));
        })
    };

    // The last instant before the lane opens: a print of the candles, drawn
    // hard against the divider with a radius that would reach well past it.
    let history = clipped(0.749, false);
    assert!(
        history.contains(&format!("{:?}", layout.history_rect().egui())),
        "a candle-pane print must carry the candle pane's clip: {history}"
    );
    assert!(
        !history.contains(&format!("{:?}", layout.chart_rect.egui())),
        "and never the whole chart's: {history}"
    );
    // ...and the tape's first print is clipped the other way.
    let lane = clipped(0.751, true);
    assert!(
        lane.contains(&format!("{:?}", layout.lane_rect().egui())),
        "a tape print must carry the tape's clip: {lane}"
    );
    assert!(layout.history_rect().right <= divider);
    assert!(layout.lane_rect().left >= divider);
}

/// The bubble pass paints what each pane's switch lets through
/// (`quantick_orderflow::projection::draws_bubble` decides which), each print
/// in its own pane, and a pass with both panes off paints nothing.
#[test]
fn the_bubble_pass_paints_what_each_panes_switch_lets_through() {
    let viewport = Viewport::new();
    let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 400.0));
    // Three bar slots plus a 300 px lane: the divider lands on x = 700.
    let layout = ProjectedLayout::new(flow_rect(rect), &viewport, 3, 0, 4, 300.0);

    // One print on each pane, from the same projection, so the only thing
    // that can separate them is the switch under test.
    let mut projection = HeatmapProjection::empty(
        true,
        quantick_orderflow::EffectiveGrouping::resolve(
            quantick_orderflow::DisplayGrouping::Native,
            rust_decimal::Decimal::ONE,
            rust_decimal::Decimal::from(100),
        ),
    );
    for (x, live) in [(0.4_f64, false), (0.9_f64, true)] {
        projection.aggressions.push(AggressionPrimitive {
            agg_id: 1,
            agg_ids: vec![1],
            generation: None,
            side: Side::Buy,
            consumed_side: BookSide::Ask,
            quantity: rust_decimal::Decimal::ONE,
            buy_share: 1.0,
            live,
            price_bucket: rust_decimal::Decimal::ONE,
            price_span: rust_decimal::Decimal::ONE,
            price: rust_decimal::Decimal::ONE,
            trade_count: 1,
            first_timestamp_ms: 0,
            last_timestamp_ms: 0,
            timestamp_quantity: rust_decimal::Decimal::ZERO,
            matched_quantity: rust_decimal::Decimal::ZERO,
            buy_quantity: rust_decimal::Decimal::ONE,
            matched_fraction: 0.0,
            liquidity_event_ids: Vec::new(),
            x,
            y: 0.5,
            size: 1.0,
            folded_marks: 0,
        });
    }

    let drawn = |chart: bool, lane: bool| {
        let style = OrderflowRenderStyle {
            aggression_layer: chart,
            lane_aggression_layer: lane,
            bubbles: BubbleStyle {
                min_radius: 20.0,
                max_radius: 20.0,
                detail_min_radius: 100.0, // cheap dots: one circle per print
                hollow_small_buys: false,
                halo_strength: 0.0,
                trail_length: 0.0,
                show_quantity_labels: false,
                show_trade_count: false,
                ..BubbleStyle::default()
            },
            ..OrderflowRenderStyle::default()
        };
        painted(|painter| {
            draw_aggression_bubbles(painter, &RenderContext::new(&projection, layout, &style))
        })
    };

    // The candles are cleared: the tape's print alone is painted, in its pane.
    let marks = drawn(false, true);
    assert_eq!(marks.matches("CircleShape").count(), 1, "{marks}");
    assert!(
        marks.contains(&format!("{:?}", layout.lane_rect().egui())),
        "{marks}"
    );
    // And the other way round.
    let marks = drawn(true, false);
    assert_eq!(marks.matches("CircleShape").count(), 1, "{marks}");
    assert!(
        marks.contains(&format!("{:?}", layout.history_rect().egui())),
        "{marks}"
    );
    assert_eq!(
        drawn(false, false),
        painted(|_| {}),
        "both off paints nothing"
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
    let colors = bubble_colors(&super::palette_for_theme(HeatmapTheme::Bookmap), &bubbles);
    let mark = BubbleMark {
        center: egui::pos2(40.0, 40.0),
        radius: 10.0,
        side: Side::Buy,
        size: 0.5,
        matched: None,
        buy_share: 1.0,
        folded: 0,
    };
    let print = painted(|painter| draw_bubble(painter, mark, &bubbles, &colors));
    let fold = painted(|painter| {
        draw_bubble(painter, BubbleMark { folded: 4, ..mark }, &bubbles, &colors)
    });
    assert_ne!(
        print, fold,
        "a fold of four marks painted exactly what one print paints"
    );
    assert!(
        fold.len() > print.len(),
        "the fold has to add ink, not swap it"
    );
    // The count itself is the label's business now (`⊕4` against a
    // cluster's `×4`); what `draw_bubble` owes is the ring, which is what
    // the dots too small for text have to rely on.

    // At dot size the count will not fit, and the ring alone has to carry
    // the statement — the part a trader must not miss is "more than one".
    let dot = BubbleMark {
        radius: 3.0,
        ..mark
    };
    let dot_print = painted(|painter| draw_bubble(painter, dot, &bubbles, &colors));
    let dot_fold =
        painted(|painter| draw_bubble(painter, BubbleMark { folded: 2, ..dot }, &bubbles, &colors));
    assert_ne!(
        dot_print, dot_fold,
        "a folded dot is indistinguishable from a single print"
    );
}
