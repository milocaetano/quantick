use super::*;

const SCALE: ViewportBubbleScale = ViewportBubbleScale {
    x_units_per_pixel: 1.0 / 22.0,
    price_units_per_pixel: 1.0,
};

#[test]
fn either_axis_changes_every_radius_smoothly_and_reversibly() {
    let normal = SCALE.radius_gain(22.0, 1.0);
    let compressed_x = SCALE.radius_gain(11.0, 1.0);
    let compressed_y = SCALE.radius_gain(22.0, 0.5);
    assert_eq!(compressed_x, compressed_y);
    assert!(compressed_x < normal);
    assert!(SCALE.radius_gain(11.0, 0.5) < compressed_x);
    assert!(SCALE.radius_gain(44.0, 1.0) > normal);
    assert_eq!(SCALE.radius_gain(22.0, 1.0), normal);
    assert!((SCALE.radius_gain(22.0001, 1.0) - normal).abs() < 0.00001);
    let radii = [1.0, 2.0, 4.0].map(|radius| radius * compressed_y);
    assert_eq!(radii[2] / radii[0], 4.0);
}

#[test]
fn finite_camera_gain_never_exceeds_the_common_envelope() {
    let mut previous = 0.0;
    for density in [0.000001, 0.001, 0.1, 1.0, 10.0, 1000.0, 1e300] {
        let gain = SCALE.radius_gain(density, density);
        assert!(gain.is_finite() && gain > previous && gain <= 1.0);
        previous = gain;
    }
    assert_eq!(SCALE.radius_gain(0.0, 1.0), 0.0);
    assert_eq!(SCALE.radius_gain(1.0, 0.0), 0.0);
    for invalid in [-1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(SCALE.radius_gain(invalid, 1.0), 1.0);
        assert!(
            ViewportBubbleScale {
                x_units_per_pixel: invalid,
                ..SCALE
            }
            .sanitized()
            .is_none()
        );
    }
}
