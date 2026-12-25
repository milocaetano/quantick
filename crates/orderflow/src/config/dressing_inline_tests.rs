use super::*;

#[test]
fn the_halo_scales_with_size() {
    let bubbles = BubbleStyle::default();
    // A sweep haloes brighter than a routine print, and alpha stays legal.
    assert!(halo_alpha(1.0, &bubbles) > halo_alpha(0.0, &bubbles));
    assert!(halo_alpha(1.0, &bubbles) <= 1.0);
    assert_eq!(
        halo_alpha(0.0, &bubbles),
        bubbles.halo_strength,
        "an unsized print gets the plain halo"
    );
    assert!(
        halo_alpha(f32::NAN, &bubbles).is_finite(),
        "a non-finite size must not poison the alpha"
    );
}
