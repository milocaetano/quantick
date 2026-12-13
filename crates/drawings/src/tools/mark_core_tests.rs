use super::*;

#[test]
fn an_up_mark_hangs_below_its_anchor_and_a_down_mark_above() {
    let anchor = pos2(100.0, 200.0);
    let up = outline(anchor, Direction::Up, DEFAULT_MARK_PX, false);
    let down = outline(anchor, Direction::Down, DEFAULT_MARK_PX, false);
    assert!(
        up.iter().all(|point| point.y > anchor.y),
        "an up mark clears the low it hangs from: {up:?}"
    );
    assert!(
        down.iter().all(|point| point.y < anchor.y),
        "a down mark clears the high it hangs from: {down:?}"
    );
}

/// Upside down the anchor's price extreme sits on the other side of the
/// candle, so the whole glyph mirrors — without this the stamp paints
/// straight across the bar it marks.
#[test]
fn an_inverted_chart_mirrors_the_hang() {
    let anchor = pos2(100.0, 200.0);
    let up = outline(anchor, Direction::Up, DEFAULT_MARK_PX, true);
    let down = outline(anchor, Direction::Down, DEFAULT_MARK_PX, true);
    assert!(
        up.iter().all(|point| point.y < anchor.y),
        "inverted, the up mark hangs above the low's pixel: {up:?}"
    );
    assert!(
        down.iter().all(|point| point.y > anchor.y),
        "and the down mark below the high's: {down:?}"
    );
}

#[test]
fn the_mark_never_touches_the_candle_it_is_about() {
    for direction in [Direction::Up, Direction::Down] {
        let anchor = pos2(0.0, 0.0);
        let nearest = outline(anchor, direction, MIN_MARK_PX, false)
            .into_iter()
            .map(|point| (point.y - anchor.y).abs())
            .fold(f32::INFINITY, f32::min);
        assert!(
            nearest >= MARK_GAP_PX,
            "{direction:?} came within {nearest} px of the bar"
        );
    }
}

#[test]
fn the_mark_is_measured_in_screen_pixels_only() {
    // The trader's rule: it does not inflate with the zoom. The only
    // input to its geometry is the chosen size, so there is nowhere for
    // a scale factor to enter.
    let anchor = pos2(50.0, 50.0);
    let small = outline(anchor, Direction::Up, MIN_MARK_PX, false);
    let large = outline(anchor, Direction::Up, MAX_MARK_PX, false);
    let height = |shape: &[Px]| {
        shape
            .iter()
            .map(|point| point.y)
            .fold(f32::NEG_INFINITY, f32::max)
            - anchor.y
    };
    assert!(height(&large) > height(&small));
    assert!((height(&small) - (MIN_MARK_PX + MARK_GAP_PX)).abs() < f32::EPSILON);
}

/// The convex parts cover the whole silhouette: every outline point is
/// a corner of one of them, and each part is convex (one turn sense).
#[test]
fn the_painted_parts_are_convex_and_cover_the_outline() {
    for (direction, inverted, opaque) in [
        (Direction::Up, false, true),
        (Direction::Down, false, true),
        (Direction::Up, true, true),
        (Direction::Up, false, false),
        (Direction::Down, true, false),
    ] {
        let outline = outline(pos2(40.0, 80.0), direction, DEFAULT_MARK_PX, inverted);
        let parts = convex_parts(&outline, opaque);
        for point in &outline {
            let on_a_side = |part: &Vec<Px>| {
                (0..part.len()).any(|i| {
                    let (a, b) = (part[i], part[(i + 1) % part.len()]);
                    let cross = (b.x - a.x) * (point.y - a.y) - (b.y - a.y) * (point.x - a.x);
                    let within = point.x >= a.x.min(b.x) - 1e-3
                        && point.x <= a.x.max(b.x) + 1e-3
                        && point.y >= a.y.min(b.y) - 1e-3
                        && point.y <= a.y.max(b.y) + 1e-3;
                    cross.abs() < 1e-3 && within
                })
            };
            assert!(
                parts.iter().any(on_a_side),
                "{point:?} ({opaque}) lies on no part's edge"
            );
        }
        for part in &parts {
            let turns: Vec<f32> = (0..part.len())
                .map(|i| {
                    let (a, b, c) = (
                        part[i],
                        part[(i + 1) % part.len()],
                        part[(i + 2) % part.len()],
                    );
                    (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x)
                })
                .collect();
            assert!(
                turns.iter().all(|turn| *turn >= 0.0) || turns.iter().all(|turn| *turn <= 0.0),
                "{direction:?} part {part:?} is not convex"
            );
        }
    }
}

#[test]
fn the_arrow_is_a_head_on_a_shaft() {
    let outline = outline(pos2(0.0, 0.0), Direction::Up, DEFAULT_MARK_PX, false);
    assert_eq!(outline.len(), 7, "tip, two shoulders, two waists, two feet");
    let widest = outline
        .iter()
        .map(|point| point.x.abs())
        .fold(0.0_f32, f32::max);
    let narrowest = outline
        .iter()
        .skip(1)
        .map(|point| point.x.abs())
        .fold(f32::INFINITY, f32::min);
    assert!(
        widest > narrowest * 2.0,
        "the head has to read as a head against the shaft"
    );
}
