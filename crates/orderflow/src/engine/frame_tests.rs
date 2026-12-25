use super::ProjectionRequest;
use crate::rebuild_cause::RequestPart;

/// A row: the change, and the request part it must name.
type RequestRow = (fn(&mut ProjectionRequest), Option<RequestPart>);

#[test]
fn a_request_change_names_its_first_changed_field() {
    let old = ProjectionRequest {
        timeline_revision: 0,
        first_bar_index: 0,
        zoom_slots: 0,
        closed: Vec::new(),
        partial: None,
        lane: true,
        on_newest_bar: true,
        lane_reference_ms: None,
        lane_now_ms: None,
        lane_end_cap_ms: None,
        price_range: (98.0, 102.0),
        dot_zoom: None,
    };
    let rows: [RequestRow; 4] = [
        (|_| {}, None),
        (
            |ask| ask.price_range.1 += 1.0,
            Some(RequestPart::PriceRange),
        ),
        (|ask| ask.lane_now_ms = Some(5), Some(RequestPart::LaneNow)),
        (
            |ask| {
                ask.price_range.0 -= 1.0;
                ask.first_bar_index = 3;
            },
            Some(RequestPart::FirstBar),
        ),
    ];
    for (row, (change, expected)) in rows.into_iter().enumerate() {
        let mut new = old.clone();
        change(&mut new);
        assert_eq!(RequestPart::changed(&old, &new), expected, "row {row}");
    }
}
