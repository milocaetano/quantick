use super::*;

#[test]
fn window_evicts_in_fifo_order() {
    let mut w = Window::new(2);
    assert_eq!(w.push(1.0), None);
    assert_eq!(w.push(2.0), None);
    assert!(w.is_full());
    assert_eq!(w.oldest(), Some(1.0));
    assert_eq!(w.push(3.0), Some(1.0));
    assert_eq!(w.oldest(), Some(2.0));
}

#[test]
fn window_tracks_nans_in_and_out() {
    let mut w = Window::new(2);
    w.push(f64::NAN);
    assert!(w.has_nan());
    w.push(1.0);
    assert!(w.has_nan(), "NaN still inside the window");
    let evicted = w.push(2.0);
    assert!(evicted.unwrap().is_nan());
    assert!(!w.has_nan(), "NaN slid out");
}

#[test]
#[should_panic(expected = "must be >= 1")]
fn zero_length_window_is_rejected() {
    let _ = Window::new(0);
}
