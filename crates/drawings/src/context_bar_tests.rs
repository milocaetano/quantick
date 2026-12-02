//! Which cells an object's bar offers, moved here with `slots` from the app.

use super::*;

const PLAIN: Capabilities = Capabilities {
    stroke_width: true,
    authored: false,
    glyph_size: false,
    settings: true,
    magnet: true,
    position: false,
    draw_again: false,
};

#[test]
fn only_a_stroke_the_trader_keeps_drawing_offers_the_pencil_first() {
    assert!(!slots(PLAIN).contains(&Slot::DrawAgain));
    let cells = slots(Capabilities {
        draw_again: true,
        ..PLAIN
    });
    assert_eq!(&cells[..3], &[Slot::Grip, Slot::DrawAgain, Slot::Separator]);
}

#[test]
fn an_unsupported_property_is_absent_not_disabled() {
    let glyph_tool = slots(Capabilities {
        stroke_width: false,
        authored: false,
        glyph_size: true,
        settings: true,
        magnet: true,
        position: false,
        draw_again: false,
    });
    assert!(!glyph_tool.contains(&Slot::Width));
    assert!(glyph_tool.contains(&Slot::GlyphSize));

    let stroke_tool = slots(PLAIN);
    assert!(stroke_tool.contains(&Slot::Width));
    assert!(!stroke_tool.contains(&Slot::GlyphSize));
}

#[test]
fn a_pinned_inspector_takes_the_gear_off_the_bar() {
    // The destination is already on screen; a button that leads where
    // the eye already is would be the dead slot the contract forbids.
    let pinned = slots(Capabilities {
        settings: false,
        ..PLAIN
    });
    assert!(!pinned.contains(&Slot::Settings));
    assert!(
        pinned.contains(&Slot::Delete),
        "everything else survives the gear leaving"
    );
}

#[test]
fn the_trash_is_isolated_by_a_hairline() {
    let cells = slots(PLAIN);
    let trash = cells.iter().position(|slot| *slot == Slot::Delete).unwrap();
    assert_eq!(
        cells[trash - 1],
        Slot::Separator,
        "a hand that misses the neighbouring button must land on nothing"
    );
}
