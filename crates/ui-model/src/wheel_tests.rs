use super::*;

fn step(unit: WheelUnit, delta: [f32; 2], shift: bool) -> WheelStep {
    WheelStep { unit, delta, shift }
}

#[test]
fn each_unit_and_shift_converts_to_points() {
    use WheelUnit::{Line, Page, Point};
    let rows = [
        (
            "points pass through",
            vec![step(Point, [0.0, 7.0], false)],
            [0.0, 7.0],
        ),
        (
            "a line is 40 points",
            vec![step(Line, [0.0, -1.0], false)],
            [0.0, -40.0],
        ),
        (
            "a page is the page height",
            vec![step(Page, [0.0, 0.5], false)],
            [0.0, 300.0],
        ),
        (
            "shift turns vertical travel horizontal",
            vec![step(Line, [0.0, 1.0], true)],
            [40.0, 0.0],
        ),
        (
            "shift keeps horizontal travel horizontal",
            vec![step(Point, [3.0, 2.0], true)],
            [5.0, 0.0],
        ),
        (
            "every step sums",
            vec![
                step(Point, [1.0, 7.0], false),
                step(Line, [0.0, 1.0], false),
            ],
            [1.0, 47.0],
        ),
        ("no step, no travel", vec![], [0.0, 0.0]),
    ];
    for (row, steps, expected) in rows {
        assert_eq!(travel(steps, 600.0), expected, "{row}");
    }
}
