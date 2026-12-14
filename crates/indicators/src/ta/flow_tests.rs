use super::*;

#[test]
fn cum_has_no_warmup() {
    let mut cum = Cum::new();
    assert_eq!(cum.push(1.5), 1.5);
    assert_eq!(cum.push(-2.0), -0.5);
}

#[test]
fn cum_nan_poisons_permanently() {
    let mut cum = Cum::new();
    cum.push(1.0);
    assert!(cum.push(f64::NAN).is_nan());
    assert!(cum.push(1.0).is_nan(), "a skipped input would be a lie");
}

#[test]
fn change_needs_n_plus_one_inputs() {
    let mut chg = Change::new(2);
    assert!(chg.push(10.0).is_nan());
    assert!(chg.push(11.0).is_nan());
    assert_eq!(chg.push(14.0), 4.0, "14 - 10");
    assert_eq!(chg.push(11.0), 0.0, "11 - 11");
}

#[test]
fn rsi_saturates_and_stays_honest() {
    // len 2: three rising closes seed both smoothers.
    let mut rsi = Rsi::new(2);
    assert!(rsi.push(1.0).is_nan());
    assert!(rsi.push(2.0).is_nan(), "only one change so far");
    assert_eq!(rsi.push(3.0), 100.0, "all gains");

    let mut falling = Rsi::new(2);
    falling.push(3.0);
    falling.push(2.0);
    assert_eq!(falling.push(1.0), 0.0, "all losses");

    let mut flat = Rsi::new(2);
    flat.push(5.0);
    flat.push(5.0);
    assert!(flat.push(5.0).is_nan(), "flat window: 0/0 is undefined");
}

#[test]
fn rsi_mixed_moves_land_between() {
    // len 2, closes 1, 3, 2: changes +2, -1.
    // up rma seed = (2 + 0)/2 = 1; down rma seed = (0 + 1)/2 = 0.5
    // rsi = 100 - 100/(1 + 1/0.5) = 100 - 100/3
    let mut rsi = Rsi::new(2);
    rsi.push(1.0);
    rsi.push(3.0);
    assert_eq!(rsi.push(2.0), 100.0 - 100.0 / 3.0);
}

#[test]
fn tr_first_bar_honors_handle_na() {
    let mut with = Tr::new(true);
    assert_eq!(with.push(10.0, 8.0, 9.0), 2.0, "degrades to high - low");
    let mut without = Tr::new(false);
    assert!(without.push(10.0, 8.0, 9.0).is_nan());
}

#[test]
fn tr_uses_previous_close_for_gaps() {
    let mut tr = Tr::new(true);
    tr.push(10.0, 8.0, 9.0);
    // Gap up: high-low = 2, |high - prev_close| = 4, |low - prev_close| = 2.
    assert_eq!(tr.push(13.0, 11.0, 12.0), 4.0);
    // Gap down: |low - prev_close| dominates: |7 - 12| = 5.
    assert_eq!(tr.push(9.0, 7.0, 8.0), 5.0);
}

#[test]
fn atr_is_rma_of_true_range() {
    // len 2, dyadic: TRs 2.0 and 4.0 seed rma = 3.0; next TR 5.0 -> 4.0.
    let mut atr = Atr::new(2);
    assert!(atr.push(10.0, 8.0, 9.0).is_nan());
    assert_eq!(atr.push(13.0, 11.0, 12.0), 3.0);
    assert_eq!(atr.push(9.0, 7.0, 8.0), 4.0);
}

#[test]
fn crossover_fires_on_the_crossing_bar_only() {
    let mut co = CrossOver::new();
    assert!(!co.push(1.0, 2.0), "below");
    assert!(co.push(3.0, 2.0), "crossed above");
    assert!(!co.push(4.0, 2.0), "still above, no re-fire");

    let mut touch = CrossOver::new();
    touch.push(2.0, 2.0);
    assert!(touch.push(3.0, 2.0), "equal counts as 'was not above'");
}

#[test]
fn crossunder_mirrors_crossover() {
    let mut cu = CrossUnder::new();
    assert!(!cu.push(3.0, 2.0));
    assert!(cu.push(1.0, 2.0));
    assert!(!cu.push(0.5, 2.0));
}

#[test]
fn cross_fires_both_directions() {
    let mut cross = Cross::new();
    assert!(!cross.push(1.0, 2.0));
    assert!(cross.push(3.0, 2.0), "up-cross");
    assert!(cross.push(1.0, 2.0), "down-cross");
}

#[test]
fn nan_never_signals_a_cross() {
    let mut co = CrossOver::new();
    co.push(1.0, 2.0);
    assert!(!co.push(f64::NAN, 2.0));
    assert!(!co.push(3.0, 2.0), "previous a is NaN: comparison false");
    assert!(!co.push(4.0, 2.0), "already above on a real bar: no fire");

    // The same series without the NaN *does* fire on the 3.0 bar — the
    // NaN suppressed exactly one signal, nothing else.
    let mut clean = CrossOver::new();
    clean.push(1.0, 2.0);
    assert!(clean.push(3.0, 2.0));
}
