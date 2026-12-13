use super::*;

#[test]
fn flat_quarter_has_only_the_centre_and_earned_outer_arc() {
    let sector = SectorGeometry::new(
        [30.0, 40.0],
        12.0,
        -std::f32::consts::FRAC_PI_2,
        std::f32::consts::FRAC_PI_2,
        0.0,
        true,
    )
    .unwrap();
    let mut vertices = Vec::new();
    sector.for_each_vertex(|point, role| vertices.push((point, role)));
    assert_eq!(vertices.len(), 8);
    assert_eq!(vertices[0], ([30.0, 40.0], 0));
    assert_eq!(vertices[1], ([30.0, 28.0], 2));
    assert_eq!(vertices[7], ([42.0, 40.0], 2));
    let mut triangles = Vec::new();
    sector.for_each_triangle(|indices| triangles.push(indices));
    assert_eq!(triangles.len(), 6);
    assert_eq!(triangles[0], [0, 1, 2]);
    assert_eq!(triangles[5], [0, 6, 7]);
    for (point, role) in &vertices[1..] {
        assert_eq!(*role, 2);
        assert!(((point[0] - 30.0).hypot(point[1] - 40.0) - 12.0).abs() < 0.00001);
    }
}

#[test]
fn shaded_native_disc_retains_both_rings_and_the_shared_light_offset() {
    let sector = SectorGeometry::new(
        [30.0, 40.0],
        10.0,
        0.0,
        std::f32::consts::TAU,
        super::super::SPHERE_LIGHT_OFFSET,
        false,
    )
    .unwrap();
    let mut vertices = Vec::new();
    sector.for_each_vertex(|point, role| vertices.push((point, role)));
    assert_eq!(vertices.len(), 43);
    assert_eq!(vertices[0], ([26.5, 36.5], 0));
    assert!(vertices[1..22].iter().all(|(_, role)| *role == 1));
    assert!(vertices[22..].iter().all(|(_, role)| *role == 2));
    let mut triangles = Vec::new();
    sector.for_each_triangle(|indices| triangles.push(indices));
    assert_eq!(triangles.len(), 60);
    assert_eq!(&triangles[..3], &[[0, 1, 2], [1, 22, 23], [1, 23, 2]]);
    assert_eq!(&triangles[57..], &[[0, 20, 21], [20, 41, 42], [20, 42, 21]]);
    assert!(
        triangles
            .iter()
            .flatten()
            .all(|index| (*index as usize) < vertices.len())
    );
}

#[test]
fn degenerate_inputs_never_produce_geometry() {
    for (center, radius, sweep) in [
        ([f32::NAN, 0.0], 12.0, 1.0),
        ([0.0, f32::INFINITY], 12.0, 1.0),
        ([0.0, 0.0], 0.0, 1.0),
        ([0.0, 0.0], -1.0, 1.0),
        ([0.0, 0.0], f32::INFINITY, 1.0),
        ([0.0, 0.0], 12.0, 0.0),
        ([0.0, 0.0], 12.0, f32::NAN),
    ] {
        assert!(SectorGeometry::new(center, radius, 0.0, sweep, 0.35, false).is_none());
    }
}
