use super::execution::{add_perimeter, label_prims};
use crate::flow_execution::FlowDisc;
use quantick_appearance::scene::{Mesh, ScenePrim};
use quantick_appearance::{FontRole, PremultipliedRgba, ResolvedTheme};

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

#[test]
fn placed_labels_paint_their_shadow_first_then_the_text_in_the_labels_font() {
    let resolved = ResolvedTheme::bundled_dark();
    let label = crate::flow_execution::FlowQuantityLabel {
        text: "12.8K".into(),
        center: [50.0, 40.0],
        radius: 20.0,
    };
    let prims = label_prims(&[([10.0, 20.0], label)], resolved);
    let [ScenePrim::Text(shadow), ScenePrim::Text(text)] = prims.as_slice() else {
        panic!("a shadow and a text");
    };
    assert_eq!(text.at, [10.0, 20.0]);
    assert_eq!(
        shadow.at,
        [11.0, 21.0],
        "the shadow sits one pixel down and right"
    );
    assert_eq!(
        (text.font, shadow.text.as_str()),
        (FontRole::ChartLabel, "12.8K")
    );
}
