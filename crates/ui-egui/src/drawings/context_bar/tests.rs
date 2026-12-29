use super::*;

const PLAIN: Capabilities = Capabilities {
    stroke_width: true,
    authored: false,
    glyph_size: false,
    settings: true,
    magnet: true,
    position: false,
    draw_again: false,
    preset: false,
    alarm: false,
};

#[test]
fn the_bar_never_borrows_the_provenance_amber() {
    // Amber promises "this data is not live". A drawing painted amber by
    // taste would spend that promise. Grep-guarded like the rail's own
    // rule and the indicators crate's libm rule.
    let source = include_str!("../context_bar.rs");
    assert!(
        !source.contains(concat!("theme::", "AM", "BER")),
        "the context bar's palette never includes the provenance amber"
    );
}

#[test]
fn the_bar_has_no_overflow_menu() {
    // Its overflow is the gear. A "more" button would mean the bar had
    // stopped being a bar, and the ceiling exists to make that visible
    // in review rather than three PRs later.
    let source = include_str!("../context_bar.rs");
    assert!(
        !source.contains(concat!("DOTS_", "THREE")),
        "the gear is the overflow; a more-menu is the failure mode"
    );
}

#[test]
fn the_bar_is_one_row_of_touch_targets() {
    // Whatever the object's capabilities, the bar stays one row tall and
    // every slot keeps the bar's button target: it is a strip, and a
    // strip that grew a second row would be a panel again.
    for caps in [
        PLAIN,
        Capabilities {
            stroke_width: false,
            authored: false,
            glyph_size: true,
            settings: false,
            magnet: true,
            position: false,
            draw_again: true,
            preset: false,
            alarm: true,
        },
    ] {
        let cells = slots(caps);
        assert_eq!(bar_size(&cells).y, BAR_HEIGHT_PX);
        for cell in cells {
            if !matches!(cell, Slot::Grip | Slot::Separator) {
                assert_eq!(
                    quantick_drawings::context_bar::slot_width(cell),
                    BAR_ICON.hit,
                    "{cell:?} lost its target"
                );
            }
        }
    }
}

#[test]
fn every_offered_width_is_inside_the_models_range() {
    for step in WIDTH_STEPS_PX {
        assert!(
            (quantick_drawings::MIN_DRAWING_WIDTH_PX..=quantick_drawings::MAX_DRAWING_WIDTH_PX)
                .contains(&step),
            "{step} px is outside the drawing model's own range"
        );
    }
}

#[test]
fn each_popover_remembers_only_a_size_that_is_its_own() {
    // The size read back from egui decides which way a popover opens, so
    // the id it is stored under has to split on everything that changes
    // that size — and on nothing else, because a fresh id costs a frame
    // of egui's invisible sizing pass right where the trader clicked.
    assert_ne!(
        popover_id(Popover::Color, false, false),
        popover_id(Popover::Width, false, false),
        "one kind never answers for another"
    );
    assert_ne!(
        popover_id(Popover::Width, false, false),
        popover_id(Popover::GlyphSize, false, false)
    );
    assert_ne!(
        popover_id(Popover::Color, true, false),
        popover_id(Popover::Color, false, false),
        "the palette with a fill row is a different height"
    );
    assert_eq!(
        popover_id(Popover::Width, true, false),
        popover_id(Popover::Width, false, false),
        "but the width rows do not read fill, so they must not split on it"
    );
    assert_eq!(
        popover_id(Popover::GlyphSize, true, false),
        popover_id(Popover::GlyphSize, false, false)
    );
}
