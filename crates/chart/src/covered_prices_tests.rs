use super::*;
use quantick_appearance::scene::{Align, Ink, TextRun};
use quantick_appearance::{FontRole, color};

/// A tag whose plate spans x 100..140 and y 50..64.
fn tag() -> [ScenePrim; 2] {
    let ink = Ink::Rgba(color::TRANSPARENT);
    [
        ScenePrim::Rect([100.0, 50.0, 140.0, 64.0], 2.0, ink),
        ScenePrim::Text(TextRun {
            at: [104.0, 57.0],
            text: "100".to_owned(),
            ink,
            align: Align::Left,
            font: FontRole::ChartAxis,
            size: 11.0,
        }),
    ]
}

#[test]
fn a_price_hides_at_one_point_over_a_candle_and_returns_three_points_clear() {
    let mut covered = CoveredPrices::default();
    // Each row: the right edge of a candle level with the tag, and whether the tag is drawn.
    for (right, drawn) in [
        (100.5, true),
        (101.0, false),
        (99.0, false),
        (97.1, false),
        (96.9, true),
        (100.5, true),
    ] {
        covered.clear();
        covered.candles.push([right - 6.0, 40.0, right, 80.0]);
        let kept = covered.uncovered(&tag()).len();
        assert_eq!(kept, if drawn { 2 } else { 0 }, "candle ending at {right}");
    }
}
