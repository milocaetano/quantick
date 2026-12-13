use super::*;

#[test]
fn highest_and_lowest_slide() {
    let mut hi = Highest::new(3);
    let mut lo = Lowest::new(3);
    for (x, expect_hi, expect_lo) in [
        (3.0, f64::NAN, f64::NAN),
        (1.0, f64::NAN, f64::NAN),
        (2.0, 3.0, 1.0),
        (0.5, 2.0, 0.5),
        (2.5, 2.5, 0.5),
    ] {
        let h = hi.push(x);
        let l = lo.push(x);
        if expect_hi.is_nan() {
            assert!(h.is_nan() && l.is_nan(), "warmup at {x}");
        } else {
            assert_eq!(h, expect_hi, "highest after {x}");
            assert_eq!(l, expect_lo, "lowest after {x}");
        }
    }
}

#[test]
fn extreme_plateaus_prefer_the_most_recent() {
    let mut hb = HighestBars::new(3);
    hb.push(5.0);
    hb.push(5.0);
    // Window [5, 5, 1]: both fives tie; ties keep the most recent (−1).
    assert_eq!(hb.push(1.0), -1.0);
}

#[test]
fn extreme_bars_offset_is_zero_on_fresh_extreme() {
    let mut hb = HighestBars::new(2);
    hb.push(1.0);
    assert_eq!(hb.push(2.0), 0.0, "current bar is the highest");
    assert_eq!(hb.push(1.5), -1.0, "the 2.0 one bar back");

    let mut lb = LowestBars::new(2);
    lb.push(2.0);
    assert_eq!(lb.push(1.0), 0.0);
    assert_eq!(lb.push(1.5), -1.0);
}

#[test]
fn extremes_gate_on_nan_in_window() {
    let mut hi = Highest::new(2);
    hi.push(1.0);
    assert!(hi.push(f64::NAN).is_nan());
    assert!(hi.push(2.0).is_nan(), "NaN still in window");
    assert_eq!(hi.push(3.0), 3.0, "recovers once NaN leaves");
}

#[test]
fn stdev_is_population_stdev() {
    let mut sd = Stdev::new(3);
    sd.push(3.0);
    sd.push(6.0);
    // Window [3, 6, 9]: mean 6, variance (9+0+9)/3 = 6.
    assert_eq!(sd.push(9.0), 6.0_f64.sqrt());
    // Constant window has zero deviation.
    let mut flat = Stdev::new(2);
    flat.push(4.0);
    assert_eq!(flat.push(4.0), 0.0);
}

#[test]
fn stdev_keeps_its_digits_at_instrument_scale() {
    // The case the exact-arithmetic test above cannot see: a tight spread
    // on a five-figure price. `sum_sq/len` and `mean²` are both ~1.09e10
    // while the variance is 4e-4, so accumulating raw values loses the
    // answer to cancellation — ulp(1.09e10) alone is ~2e-6, five orders
    // of magnitude above what the result needs to resolve.
    let base = 104_532.0_f64;
    let mut sd = Stdev::new(4);
    for step in [0.02, -0.02, 0.02, -0.02] {
        sd.push(base + step);
    }
    let deviation = sd.push(base + 0.02);
    assert!(
        (deviation - 0.02).abs() < 1e-9,
        "expected 0.02, got {deviation} — the accumulator lost its digits"
    );
}

#[test]
fn window_sum_slides_and_recovers_from_nan() {
    let mut ws = WindowSum::new(2);
    assert!(ws.push(1.0).is_nan());
    assert_eq!(ws.push(2.0), 3.0);
    assert!(ws.push(f64::NAN).is_nan());
    assert!(ws.push(4.0).is_nan());
    assert_eq!(ws.push(6.0), 10.0);
}

#[test]
fn valuewhen_tracks_occurrences() {
    let mut vw = ValueWhen::new(0);
    assert!(vw.push(false, 1.0).is_nan(), "no occurrence yet");
    assert_eq!(vw.push(true, 2.0), 2.0, "current bar counts");
    assert_eq!(vw.push(false, 3.0), 2.0, "held until the next");
    assert_eq!(vw.push(true, 4.0), 4.0);

    let mut second = ValueWhen::new(1);
    second.push(true, 10.0);
    assert!(second.push(false, 0.0).is_nan(), "only one occurrence");
    assert_eq!(second.push(true, 20.0), 10.0, "one before the latest");
}

#[test]
fn barssince_counts_from_the_last_occurrence() {
    let mut bs = BarsSince::new();
    assert!(bs.push(false).is_nan(), "never true yet");
    assert_eq!(bs.push(true), 0.0);
    assert_eq!(bs.push(false), 1.0);
    assert_eq!(bs.push(false), 2.0);
    assert_eq!(bs.push(true), 0.0);
}
