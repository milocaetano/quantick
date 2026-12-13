use super::*;
use crate::flow_execution::{FlowDisc, FlowRegionRole};

#[test]
fn compact_legend_wraps_without_exceeding_width() {
    let layout = flow_chrome_layout(&[90.0, 90.0, 90.0], 190.0, 17.0, 3.0);
    assert_eq!(layout.positions, [[0.0, 0.0], [93.0, 0.0], [0.0, 17.0]]);
    assert!(layout.size[0] <= 190.0);
    assert_eq!(layout.size[1], 34.0);
}

fn region(x: f32, y: f32, radius: f32) -> FlowRegionVisual {
    let disc = FlowDisc {
        center: [x, y],
        radius,
    };
    FlowRegionVisual {
        dot_index: 0,
        role: FlowRegionRole::Peak,
        source_disc: disc,
        disc,
        unresolved_overlap: false,
    }
}

#[test]
fn chrome_preserves_header_position_or_stands_down_in_any_order() {
    let area = [[0.0, 0.0], [600.0, 400.0]];
    let panel = [[8.0, 48.0], [328.0, 88.0]];
    let regions = [region(200.0, 55.0, 24.0), region(240.0, 100.0, 15.0)];
    assert_eq!(place_flow_chrome(area, panel, &regions), None);
    assert_eq!(
        place_flow_chrome(area, panel, &[regions[1], regions[0]]),
        None
    );
    assert_eq!(
        place_flow_chrome(area, panel, &[region(500.0, 55.0, 24.0)]),
        Some(panel)
    );
}

#[test]
fn chrome_never_migrates_through_a_chain_of_spheres_into_price_content() {
    let area = [[0.0, 0.0], [480.0, 700.0]];
    let caption = [[8.0, 28.0], [328.0, 50.0]];
    let regions: Vec<_> = (0..12)
        .map(|index| region(200.0, 45.0 + index as f32 * 50.0, 24.0))
        .collect();
    assert_eq!(place_flow_chrome(area, caption, &regions), None);
    let compact = [[8.0, 28.0], [160.0, 72.0]];
    assert_eq!(place_flow_chrome(area, compact, &regions), Some(compact));
}

#[test]
fn chrome_requires_a_complete_bounded_header_footprint() {
    let area = [[0.0, 0.0], [400.0, 80.0]];
    assert_eq!(
        place_flow_chrome(area, [[8.0, 28.0], [328.0, 81.0]], &[]),
        None
    );
    assert_eq!(
        place_flow_chrome(
            [[0.0, 0.0], [400.0, 200.0]],
            [[8.0, 10.0], [328.0, 107.0]],
            &[]
        ),
        None
    );
    let panel = [[8.0, 10.0], [328.0, 106.0]];
    assert_eq!(
        place_flow_chrome([[0.0, 0.0], [400.0, 200.0]], panel, &[]),
        Some(panel)
    );
}

#[test]
fn wrapped_chrome_stands_down_when_no_gap_fits_without_changing_marks() {
    let area = [[0.0, 0.0], [200.0, 100.0]];
    let panel = [[8.0, 30.0], [190.0, 80.0]];
    let regions = [region(100.0, 75.0, 30.0)];
    assert_eq!(place_flow_chrome(area, panel, &regions), None);
    assert_eq!(place_flow_chrome(area, panel, &[]), Some(panel));
    assert_eq!(regions[0].disc.center, [100.0, 75.0]);
    assert_eq!(regions[0].disc.radius, 30.0);
}
