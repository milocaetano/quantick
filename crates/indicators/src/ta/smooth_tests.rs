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
