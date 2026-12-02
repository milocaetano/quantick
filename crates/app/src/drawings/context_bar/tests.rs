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
    // Every bar `capabilities` can ask for: width and glyph size are one
    // or the other, everything else may come or go. The fullest is an
    // assistant's pointer-anchored object, author chip and all.
    let functional = (0..128_u8)
        .map(|bits| {
            let caps = Capabilities {
                stroke_width: bits & 1 != 0,
                // A position is drawn with strokes: it has no type size.
                glyph_size: bits & 1 == 0 && bits & 64 == 0,
                authored: bits & 2 != 0,
                settings: bits & 4 != 0,
                magnet: bits & 16 != 0,
                draw_again: bits & 32 != 0,
                position: bits & 64 != 0,
            };
            slots(caps)
                .into_iter()
                .filter(|slot| !matches!(slot, Slot::Grip | Slot::Separator))
                .count()
        })
        .max()
        .unwrap_or_default();
    // Ten: the object's own magnet joined Lock, both switches a trader
    // flips on the object under their eye mid-session, on a bar that
    // already carried an assistant's author chip. Eleven: the pencil's
    // own draw-again, so a trader sketching stroke after stroke never
    // goes back to the rail between them. The ceiling is the fullest
    // bar today; a new slot has to argue past it here.
    const CEILING: usize = 11;
    assert!(
        functional <= CEILING,
        "the bar holds at most {CEILING} functional slots; found {functional}"
    );
    assert_eq!(functional, CEILING, "the ceiling is the fullest real bar");
}

#[test]
fn duplicate_names_the_two_key_copy_paste_workflow() {
    assert!(DUPLICATE_HOVER_TEXT.contains("Ctrl+C, Ctrl+V"));
}

#[test]
fn the_bar_is_one_row_of_touch_targets() {
    // Whatever the object's capabilities, the bar stays one row tall and
    // every slot keeps the rail's 32 px target: it is a strip, and a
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
        },
    ] {
        let cells = slots(caps);
        assert_eq!(bar_size(&cells).y, BAR_HEIGHT_PX);
        for cell in cells {
            if !matches!(cell, Slot::Grip | Slot::Separator) {
                assert_eq!(
                    quantick_drawings::context_bar::slot_width(cell),
                    TOOLRAIL_ICON.hit,
                    "{cell:?} lost its target"
                );
            }
        }
    }
}

#[test]
fn sharing_sits_beside_hide_and_names_both_states() {
    let cells = slots(PLAIN);
    let hide = cells.iter().position(|slot| *slot == Slot::Hide).unwrap();
    assert_eq!(cells[hide + 1], Slot::Sharing);
    assert_eq!(
        SHARING_HOVER,
        ["Show on all timeframes", "Show only on this chart"]
    );
}

#[test]
fn the_magnet_sits_beside_lock_and_only_where_it_snaps() {
    let cells = slots(PLAIN);
    let lock = cells.iter().position(|slot| *slot == Slot::Lock).unwrap();
    assert_eq!(cells[lock + 1], Slot::Magnet);
    assert_eq!(magnet_control(false).1, "Snap this drawing to OHLC");
    assert_eq!(magnet_control(true).1, "Stop snapping this drawing to OHLC");
    let own_rule = slots(Capabilities {
        magnet: false,
        ..PLAIN
    });
    assert!(
        !own_rule.contains(&Slot::Magnet),
        "a tool that snaps by its own rule has no dead magnet"
    );
}

#[test]
fn every_offered_width_is_inside_the_models_range() {
    for step in WIDTH_STEPS_PX {
        assert!(
            (super::super::MIN_DRAWING_WIDTH_PX..=super::super::MAX_DRAWING_WIDTH_PX)
                .contains(&step),
            "{step} px is outside the drawing model's own range"
        );
    }
}

#[test]
fn suppression_closes_any_open_popover() {
    let mut bar = ContextBar::default();
    bar.toggle(Popover::Color, egui::Rect::ZERO);
    assert!(bar.popover_open());
    bar.suppress_gesture();
    assert!(!bar.popover_open(), "a popover cannot outlive its bar");
}

#[test]
fn a_second_click_on_the_same_slot_closes_its_popover() {
    let mut bar = ContextBar::default();
    bar.toggle(Popover::Width, egui::Rect::ZERO);
    assert!(bar.popover_open());
    bar.toggle(Popover::Width, egui::Rect::ZERO);
    assert!(!bar.popover_open());
}

#[test]
fn only_an_open_popover_owns_a_press_on_its_layer() {
    let mut bar = ContextBar::default();
    let id = egui::Id::new("popover");
    let layer = Some(egui::LayerId::new(egui::Order::Foreground, id));
    bar.popover_layer = Some(id);
    let elsewhere = Some((egui::pos2(500.0, 500.0), 3.0));
    assert!(
        !bar.owns_press(elsewhere, layer),
        "a closed popover owns nothing"
    );
    bar.open = Popover::Color;
    assert!(bar.owns_press(Some((egui::pos2(500.0, 500.0), 4.0)), layer));
    assert!(
        bar.owns_press(None, None),
        "the release frame is still owned"
    );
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

#[test]
fn a_new_selection_still_drops_what_belonged_to_the_old_object() {
    // The popover hangs off a slot of the bar as it stood for the object
    // that is no longer selected, and the rect is what the wake radius
    // measures against. Both are stale the instant the selection moves.
    let mut bar = ContextBar::default();
    bar.note_selection(Some(0));
    bar.toggle(Popover::Width, egui::Rect::ZERO);
    assert!(bar.popover_open());
    assert!(bar.note_selection(Some(1)));
    assert!(!bar.popover_open(), "a popover cannot outlive its object");
}
