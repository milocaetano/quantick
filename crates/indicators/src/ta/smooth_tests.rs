use super::*;

#[test]
fn sma_warms_up_then_slides() {
    let mut sma = Sma::new(3);
    assert!(sma.push(3.0).is_nan());
    assert!(sma.push(6.0).is_nan());
    assert_eq!(sma.push(9.0), 6.0);
    assert_eq!(sma.push(12.0), 9.0);
    assert_eq!(sma.push(3.0), 8.0);
}

#[test]
fn sma_nan_poisons_only_while_in_window() {
    let mut sma = Sma::new(2);
    sma.push(1.0);
    assert!(sma.push(f64::NAN).is_nan());
    assert!(sma.push(3.0).is_nan(), "NaN still in window");
    assert_eq!(sma.push(5.0), 4.0, "recovers exactly once NaN leaves");
}

#[test]
fn ema_seeds_with_sma_then_smooths() {
    // len 3 => alpha = 0.5; all values dyadic => exact assertions.
    let mut ema = Ema::new(3);
    assert!(ema.push(3.0).is_nan());
    assert!(ema.push(6.0).is_nan());
    assert_eq!(ema.push(9.0), 6.0, "seed = SMA of first 3");
    assert_eq!(ema.push(12.0), 9.0);
    assert_eq!(ema.push(15.0), 12.0);
}

#[test]
fn ema_nan_skips_and_holds() {
    let mut ema = Ema::new(3);
    ema.push(3.0);
    ema.push(6.0);
    assert_eq!(ema.push(9.0), 6.0);
    assert!(ema.push(f64::NAN).is_nan());
    assert_eq!(ema.push(12.0), 9.0, "state did not advance on the NaN");
}

#[test]
fn ema_nan_during_warmup_does_not_count() {
    let mut ema = Ema::new(2);
    ema.push(1.0);
    assert!(ema.push(f64::NAN).is_nan());
    assert_eq!(ema.push(3.0), 2.0, "seed = SMA of first 2 non-NaN values");
}

#[test]
fn rma_uses_one_over_len() {
    // len 2 => alpha = 0.5, dyadic again.
    let mut rma = Rma::new(2);
    assert!(rma.push(2.0).is_nan());
    assert_eq!(rma.push(4.0), 3.0, "seed = SMA of first 2");
    assert_eq!(rma.push(5.0), 4.0);
}

#[test]
fn wma_weights_newest_heaviest() {
    let mut wma = Wma::new(3);
    assert!(wma.push(3.0).is_nan());
    assert!(wma.push(6.0).is_nan());
    // (1*3 + 2*6 + 3*9) / 6 = 42/6
    assert_eq!(wma.push(9.0), 7.0);
    // (1*6 + 2*9 + 3*12) / 6 = 60/6
    assert_eq!(wma.push(12.0), 10.0);
    // (1*9 + 2*12 + 3*3) / 6 = 42/6
    assert_eq!(wma.push(3.0), 7.0);
}

#[test]
fn wma_recovers_after_nan_leaves() {
    let mut wma = Wma::new(2);
    wma.push(1.0);
    assert!(wma.push(f64::NAN).is_nan());
    assert!(wma.push(4.0).is_nan(), "NaN still in window");
    // window [4, 6]: (1*4 + 2*6) / 3 = 16/3
    assert_eq!(wma.push(6.0), 16.0 / 3.0);
}

#[test]
fn vwma_weights_by_volume() {
    let mut vwma = Vwma::new(2);
    assert!(vwma.push(10.0, 1.0).is_nan());
    // (10*1 + 20*3) / (1 + 3) = 70/4
    assert_eq!(vwma.push(20.0, 3.0), 17.5);
}

#[test]
fn vwma_zero_volume_window_is_na_not_inf() {
    let mut vwma = Vwma::new(2);
    vwma.push(10.0, 0.0);
    assert!(vwma.push(20.0, 0.0).is_nan());
}

#[test]
fn vwma_zero_volume_after_real_volume_is_na_not_a_residue() {
    // The volumes are deliberately non-dyadic: adding then evicting them
    // leaves the running sum at ~2.8e-17 rather than exactly 0.0, so a
    // guard written `den == 0.0` divides one residue by another and
    // returns a number in the thousands instead of `na`.
    let mut vwma = Vwma::new(2);
    vwma.push(10.0, 0.1);
    vwma.push(20.0, 0.2);
    vwma.push(30.0, 0.0);
    assert!(
        vwma.push(40.0, 0.0).is_nan(),
        "a window with no volume has no volume-weighted price"
    );
}
