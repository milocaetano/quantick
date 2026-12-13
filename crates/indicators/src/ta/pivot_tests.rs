use super::*;

#[test]
fn a_pivot_confirms_right_bars_later() {
    // left=2, right=2 over 1,2,5,3,2: the 5 is confirmed on the last push.
    let mut ph = PivotHigh::new(2, 2);
    for x in [1.0, 2.0, 5.0, 3.0] {
        assert!(ph.push(x).is_nan());
    }
    assert_eq!(ph.push(2.0), 5.0);
    // Sliding on, no new pivot yet.
    assert!(ph.push(4.0).is_nan());
}

#[test]
fn plateaus_are_not_pivots() {
    let mut ph = PivotHigh::new(1, 1);
    ph.push(1.0);
    ph.push(5.0);
    assert!(ph.push(5.0).is_nan(), "tie with the right neighbour");
    let mut strict = PivotHigh::new(1, 1);
    strict.push(1.0);
    strict.push(5.0);
    assert_eq!(strict.push(4.0), 5.0);
}

#[test]
fn pivot_low_mirrors() {
    let mut pl = PivotLow::new(1, 1);
    pl.push(3.0);
    pl.push(1.0);
    assert_eq!(pl.push(2.0), 1.0);
}

#[test]
fn nan_in_window_defers_confirmation() {
    let mut ph = PivotHigh::new(1, 1);
    ph.push(1.0);
    ph.push(5.0);
    assert!(ph.push(f64::NAN).is_nan());
    assert!(ph.push(2.0).is_nan(), "NaN still inside");
    // Window [2, 9, 3]: fresh pivot once clean again.
    ph.push(9.0);
    assert_eq!(ph.push(3.0), 9.0);
}
