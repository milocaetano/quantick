use super::*;

#[test]
fn a_lit_halo_is_about_three_pixels_on_an_ordinary_bubble_and_bounded() {
    assert_eq!(lit_halo_width(12.0), 3.0);
    assert_eq!(lit_halo_width(2.0), 1.5);
    assert_eq!(lit_halo_width(40.0), 3.5);
    assert!(lit_halo_width(12.0) > separator_ring_width(12.0));
}
