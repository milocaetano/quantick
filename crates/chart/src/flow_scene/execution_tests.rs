use super::execution::{add_perimeter, disc_clipped, label_origin, label_prims, place_labels};
use crate::flow_execution::FlowDisc;
use crate::flow_execution::FlowQuantityLabel;
use crate::flow_geometry::FlowRect;
use quantick_appearance::scene::TextMeasure;
use quantick_appearance::scene::{Mesh, ScenePrim};
use quantick_appearance::{FontRole, PremultipliedRgba, ResolvedTheme};
use quantick_orderflow::config::painting::{
    LABEL_FONT_SCALE, LABEL_MAX_FONT_PX, LABEL_MIN_FONT_PX,
};

#[test]
fn perimeters_never_expand_past_or_fill_the_earned_disc_even_at_subpixel_radii() {
    let color = PremultipliedRgba::from_premultiplied([255, 0, 0, 255]);
    for radius in [0.01, 0.2, 1.0, 3.0, 12.0] {
        let disc = FlowDisc {
            center: [5.0, 7.0],
            radius,
        };
        let mut mesh = Mesh::default();
        add_perimeter(&mut mesh, disc, 0.0, std::f64::consts::TAU, color);
        assert!(!mesh.vertices.is_empty(), "radius {radius} draws a rim");
        for ([x, y], _) in &mesh.vertices {
            let distance = (x - 5.0).hypot(y - 7.0);
            assert!(
                distance <= radius + 0.00001,
                "radius {radius}: outside the disc"
            );
            assert!(
                distance >= radius * 0.75 - 0.00001,
                "radius {radius}: filled"
            );
        }
    }
}

/// Glyphs of a fixed advance, so a label's size follows its font size alone.
struct Fixed;
impl TextMeasure for Fixed {
    fn measure(&self, text: &str, _: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * size * 0.6, size * 1.2]
    }
}

fn label(text: &str, center: [f32; 2], radius: f32) -> FlowQuantityLabel {
    FlowQuantityLabel {
        text: text.into(),
        center,
        radius,
    }
}

const AREA: [[f32; 2]; 2] = [[0.0, 0.0], [400.0, 300.0]];

#[test]
fn a_placed_label_is_centred_on_its_sphere_in_the_configured_font() {
    let placed = place_labels(
        vec![label("123.4", [100.0, 90.0], 60.0)],
        AREA,
        &Fixed,
        false,
    );
    assert_eq!(placed.len(), 1, "a roomy sphere carries its quantity");
    let font = (60.0 * LABEL_FONT_SCALE).clamp(LABEL_MIN_FONT_PX, LABEL_MAX_FONT_PX);
    let [w, h] = Fixed.measure("123.4", FontRole::ChartLabel, font);
    assert_eq!(placed[0].0, [100.0 - w / 2.0, 90.0 - h / 2.0]);
    let prims = label_prims(&placed, ResolvedTheme::bundled_dark());
    let [_, ScenePrim::Text(text)] = prims.as_slice() else {
        panic!("a shadow and a text")
    };
    assert_eq!((text.font, text.size), (FontRole::ChartLabel, font));
}

#[test]
fn a_fifteen_pixel_peak_sphere_carries_its_compact_quantity() {
    let compact = quantick_orderflow::config::labels::format_quantity_compact(86_307.into());
    let placed = place_labels(
        vec![label(&compact, [200.0, 150.0], 15.1)],
        AREA,
        &Fixed,
        true,
    );
    assert_eq!(placed.len(), 1, "{compact} fits a 15.1 px sphere");
}

#[test]
fn colliding_labels_never_overlap_and_off_screen_ones_are_skipped() {
    let labels = (0..12)
        .map(|index| label("12.8K", [200.0 + index as f32 * 9.0, 150.0], 30.0))
        .chain([label("9.9K", [2.0, 150.0], 30.0)])
        .collect();
    let placed = place_labels(labels, AREA, &Fixed, false);
    assert!(placed.len() < 12, "the crowd thins out");
    assert!(
        placed.iter().all(|(at, _)| at[0] >= 0.0),
        "none leaves the area"
    );
    let boxes: Vec<_> = placed
        .iter()
        .map(|(at, label)| {
            let font =
                (label.radius * LABEL_FONT_SCALE).clamp(LABEL_MIN_FONT_PX, LABEL_MAX_FONT_PX);
            let [w, h] = Fixed.measure(&label.text, FontRole::ChartLabel, font);
            [at[0], at[1], at[0] + w, at[1] + h]
        })
        .collect();
    for (index, a) in boxes.iter().enumerate() {
        for b in &boxes[index + 1..] {
            let apart = a[2] < b[0] || b[2] < a[0] || a[3] < b[1] || b[3] < a[1];
            assert!(apart, "{a:?} overlaps {b:?}");
        }
    }
}

#[test]
fn an_opening_disc_past_the_pane_reads_clipped_and_its_label_stays_inside() {
    let history = FlowRect {
        left: 0.0,
        top: 0.0,
        right: 200.0,
        bottom: 100.0,
    };
    let disc = |center, radius| FlowDisc { center, radius };
    assert!(!disc_clipped(history, disc([100.0, 50.0], 30.0)), "inside");
    assert!(
        disc_clipped(history, disc([190.0, 50.0], 30.0)),
        "past the right edge"
    );
    assert!(
        disc_clipped(history, disc([100.0, 50.0], 80.0)),
        "giant circumference"
    );
    assert_eq!(
        label_origin(history, [100.0, 50.0], [40.0, 10.0]),
        [80.0, 45.0]
    );
    assert_eq!(
        label_origin(history, [1000.0, -5.0], [40.0, 10.0]),
        [160.0, 0.0]
    );
}
