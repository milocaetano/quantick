use super::*;

/// A closed tape's rail narrows what an object spans by its width, and the
/// area it is placed in by the same: the choice of side does not move.
#[test]
fn a_closed_tapes_rail_moves_no_side_for_an_object_spanning_the_candles() {
    let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1_000.0, 600.0));
    let size = egui::vec2(220.0, 160.0);
    let at = |candles_right: Option<f32>| {
        let chart = crate::bands::drawing_area(whole, candles_right);
        let bbox = egui::Rect::from_min_max(
            egui::pos2(chart.left(), 280.0),
            egui::pos2(chart.right(), 320.0),
        );
        (placement(chart, bbox, size), bbox)
    };
    let rail = whole.right() - quantick_orderflow::LANE_FOLD_RAIL_PX;
    let ((closed, bbox), (open, _)) = (at(Some(rail)), at(None));
    assert_eq!(closed.top, open.top, "the same side either way");
    assert!(closed.top >= bbox.bottom(), "below the band: {closed:?}");
    assert_eq!(closed.max_width, open.max_width);
}
