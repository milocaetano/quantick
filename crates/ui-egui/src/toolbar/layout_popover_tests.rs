use crate::canvas_layout::LAYOUT_PRESETS;

/// The popover reads the registry: no preset id is spelled here.
#[test]
fn the_popover_names_no_preset_of_its_own() {
    let source = include_str!("layout_popover.rs");
    for preset in LAYOUT_PRESETS {
        assert!(
            !source.contains(&format!("\"{}\"", preset.id)),
            "{}",
            preset.id
        );
    }
}
