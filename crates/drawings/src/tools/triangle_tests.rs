use super::*;

/// Three corners on one line are a line, not a triangle — and that is
/// exactly where the pointer stands the instant the drag that drew the
/// first side lets go.
#[test]
fn the_third_corner_never_lands_on_the_first_side() {
    let start = pos2(100.0, 200.0);
    let end = pos2(300.0, 140.0);
    let shaped = TOOL.pending_anchor(&[start, end], end, Constrain::Free);
    let side = end - start;
    // Twice the triangle's area: zero exactly when the corners are
    // collinear, whatever the units. Divided back by the side gives the
    // height in pixels, which is the number worth asserting on.
    let cross = side.x * (shaped.y - start.y) - side.y * (shaped.x - start.x);
    let height = cross.abs() / side.length();
    // A number of its own, not the constant: a floor shrunk to nothing
    // has to fail here rather than pass vacuously.
    assert!(
        height > 1.0,
        "the triangle stands off its own first side, height was {height}"
    );
    assert!(
        (height - MIN_BORN_HEIGHT_PX).abs() < 1e-2,
        "and it stands exactly at the floor, height was {height}"
    );
}

/// A corner the trader has already carried clear of the side is theirs.
#[test]
fn a_corner_clear_of_the_first_side_is_left_alone() {
    let start = pos2(100.0, 200.0);
    let end = pos2(300.0, 140.0);
    let cursor = pos2(200.0, 300.0);
    assert_eq!(
        TOOL.pending_anchor(&[start, end], cursor, Constrain::Free),
        cursor
    );
}
