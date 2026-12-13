use super::*;

#[test]
fn active_tint_is_the_accent_at_22_percent() {
    // Compare through the same constructor: egui stores premultiplied
    // colour, so the raw channel accessors do not round-trip the input.
    let tint = active_tint(ACCENT);
    assert_eq!(tint, Color32::from_rgba_unmultiplied(0x8A, 0xB4, 0xF8, 56));
    assert_eq!(tint.a(), 56);
}

#[test]
fn press_tint_is_one_step_deeper_than_active() {
    let tint = press_tint(ACCENT);
    assert_eq!(tint, Color32::from_rgba_unmultiplied(0x8A, 0xB4, 0xF8, 84));
    assert!(
        tint.a() > active_tint(ACCENT).a(),
        "a press on an armed button must be distinguishable"
    );
}
