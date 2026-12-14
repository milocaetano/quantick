use super::*;

#[test]
fn active_tint_is_the_accent_at_22_percent() {
    // egui 0.29's premultiplied accent at alpha 56: 0.32 premultiplies
    // `from_rgba_unmultiplied` in gamma space (#5824), so it is written out.
    let tint = active_tint(ACCENT);
    assert_eq!(tint, Color32::from_rgba_premultiplied(0x43, 0x59, 0x7D, 56));
    assert_eq!(tint.a(), 56);
}

#[test]
fn press_tint_is_one_step_deeper_than_active() {
    let tint = press_tint(ACCENT);
    assert_eq!(tint, Color32::from_rgba_premultiplied(0x52, 0x6C, 0x97, 84));
    assert!(
        tint.a() > active_tint(ACCENT).a(),
        "a press on an armed button must be distinguishable"
    );
}
