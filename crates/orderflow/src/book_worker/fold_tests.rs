//! [`fold_parked`]: only a layout request absorbs the one parked before it.

use super::*;
use quantick_engine::Side;

fn request(first_bar_index: usize) -> ProjectionRequest {
    ProjectionRequest {
        timeline_revision: 1,
        first_bar_index,
        zoom_slots: 0,
        closed: Vec::new(),
        partial: None,
        lane: false,
        on_newest_bar: true,
        lane_reference_ms: None,
        lane_now_ms: None,
        lane_end_cap_ms: None,
        price_range: (90.0, 110.0),
        dot_zoom: None,
    }
}

fn layout(first_bar_index: usize) -> BookCommand {
    BookCommand::Project(Box::new(request(first_bar_index).into()))
}

fn print() -> BookCommand {
    BookCommand::Trade(Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: Side::Buy,
    })
}

#[test]
fn the_newest_layout_replaces_a_parked_layout() {
    let mut older = layout(1);
    assert!(fold_parked(&mut older, layout(7)).is_none());
    assert!(matches!(&older, BookCommand::Project(r) if r.leading() == Some(&request(7))));
}

#[test]
fn prints_depth_and_configuration_keep_their_place() {
    let mut older = print();
    assert!(
        fold_parked(&mut older, print()).is_some(),
        "prints never fold"
    );
    assert!(fold_parked(&mut older, layout(1)).is_some());
    let mut layout = layout(1);
    assert!(
        fold_parked(&mut layout, print()).is_some(),
        "a print after a layout"
    );
    let mut config = BookCommand::ApplyVisualConfig(Box::default());
    assert!(
        fold_parked(&mut config, BookCommand::ApplyVisualConfig(Box::default())).is_some(),
        "a configuration change can prune history; the next one must not skip it"
    );
}
