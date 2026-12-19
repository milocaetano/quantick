use super::*;

/// Every distinct label size is a new glyph size for the painter's font
/// atlas, so a continuous zoom or drag must land on the ladder's few rungs,
/// never on a fresh fractional size per frame.
#[test]
fn a_continuous_radius_sweep_lands_on_the_ladders_few_sizes() {
    let mut sizes: Vec<u32> = (0..=40_000)
        .map(|step| label_font_px(step as f32 * 0.001))
        .map(f32::to_bits)
        .collect();
    sizes.sort_unstable();
    sizes.dedup();
    let rungs = (LABEL_MAX_FONT_PX - LABEL_MIN_FONT_PX) as usize + 1;
    assert_eq!(sizes.len(), rungs, "one size per whole point, {sizes:?}");
    assert_eq!(label_font_px(0.0), LABEL_MIN_FONT_PX);
    assert_eq!(label_font_px(1_000.0), LABEL_MAX_FONT_PX);
}
