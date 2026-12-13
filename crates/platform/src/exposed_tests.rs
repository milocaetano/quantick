use super::*;
#[test]
fn native_window_titles_map_only_our_bounded_identity_format() {
    assert_eq!(parse(&window_title(17)), Some(17));
    for title in [
        "Quantick",
        "Other app",
        "Quantick - Market window -1",
        "Quantick - Market window 18446744073709551616",
    ] {
        assert!(parse(title).is_none());
    }
}

#[test]
fn a_non_finite_point_exposes_no_window() {
    assert_eq!(window_at(f32::NAN, 0.0), None);
    assert_eq!(window_at(0.0, f32::INFINITY), None);
}
