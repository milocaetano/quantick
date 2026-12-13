use super::*;

#[test]
fn tiny_and_giant_perimeters_preserve_the_earned_outer_radius() {
    for radius in [0.01, 0.2, 1.0, 3.0, 12.0, 120.0, 1200.0] {
        let plain: Vec<_> =
            inner_perimeter_quads(radius, 0.0, std::f64::consts::TAU, false).collect();
        let dashed: Vec<_> =
            inner_perimeter_quads(radius, 0.0, std::f64::consts::TAU, true).collect();
        for quads in [&plain, &dashed] {
            assert!(!quads.is_empty());
            for [x, y] in quads.iter().flatten() {
                let distance = x.hypot(*y);
                assert!(distance <= radius * 1.000001);
                assert!(distance >= radius * 0.749999);
            }
        }
        assert_ne!(plain, dashed);
    }
}

#[test]
fn invalid_geometry_has_no_vertices() {
    for radius in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(
            inner_perimeter_quads(radius, 0.0, 1.0, true)
                .next()
                .is_none()
        );
    }
    for sweep in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(
            inner_perimeter_quads(12.0, 0.0, sweep, true)
                .next()
                .is_none()
        );
    }
}
