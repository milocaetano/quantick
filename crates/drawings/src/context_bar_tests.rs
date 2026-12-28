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
    preset: false,
    alarm: false,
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
        preset: false,
        alarm: false,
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

/// One `tool_id` object placed over two dated bars, as the bar reads it.
fn placed(tool_id: &str) -> Drawing<DrawingTool> {
    let tool = DrawingTool::by_id(tool_id).expect("registered");
    let mut drawings = crate::Drawings::default();
    for (bar, price) in [(0.5, 40.0), (1.5, 60.0)] {
        drawings.place(tool, crate::ChartPoint::at_time(bar, price, Some(1_000)));
    }
    drawings.items()[0].clone()
}

fn facts(drawing: &Drawing<DrawingTool>) -> BarFacts {
    BarFacts::of(drawing, None, false, false)
}

/// The confirm words only ever stand for a locked object, and a pinned
/// inspector takes the gear away.
#[test]
fn the_facts_read_the_object_and_the_chrome() {
    let mut line = placed("trend-line");
    let read = BarFacts::of(&line, None, true, true);
    assert!(!read.settings_available, "pinned");
    assert!(
        !read.confirming_delete,
        "an unlocked object deletes at once"
    );
    assert_eq!((read.tool_name, read.glyph_size), ("Trend line", None));
    line.locked = true;
    assert!(BarFacts::of(&line, None, false, true).confirming_delete);
    assert!(
        capabilities(&facts(&placed("text"))).glyph_size,
        "a note sizes its type"
    );
    assert!(capabilities(&facts(&placed("long-position"))).position);
}

/// Each icon button's glyph, hover, lit state and press, per fact that moves it.
#[test]
fn each_icon_button_says_what_it_does() {
    let plain = facts(&placed("trend-line"));
    let mut on = plain.clone();
    (on.locked, on.hidden, on.shared, on.magnet) = (true, true, true, Some(true));
    let rows: [(&str, Slot, &BarFacts, &str, &str, bool, BarPress); 10] = [
        (
            "duplicate",
            Slot::Duplicate,
            &plain,
            icons::COPY_SIMPLE,
            DUPLICATE_HOVER_TEXT,
            false,
            BarPress::Duplicate,
        ),
        (
            "unlocked",
            Slot::Lock,
            &plain,
            icons::LOCK_SIMPLE_OPEN,
            "Lock drawing",
            false,
            BarPress::ToggleLock,
        ),
        (
            "locked",
            Slot::Lock,
            &on,
            icons::LOCK_SIMPLE,
            "Unlock drawing",
            true,
            BarPress::ToggleLock,
        ),
        (
            "magnet off",
            Slot::Magnet,
            &plain,
            icons::MAGNET,
            "Snap this drawing to OHLC",
            false,
            BarPress::ToggleMagnet,
        ),
        (
            "magnet on",
            Slot::Magnet,
            &on,
            icons::MAGNET,
            "Stop snapping this drawing to OHLC",
            true,
            BarPress::ToggleMagnet,
        ),
        (
            "shown",
            Slot::Hide,
            &plain,
            icons::EYE,
            "Hide drawing",
            false,
            BarPress::ToggleHidden,
        ),
        (
            "hidden",
            Slot::Hide,
            &on,
            icons::EYE_SLASH,
            "Show this drawing again",
            true,
            BarPress::ToggleHidden,
        ),
        (
            "this chart",
            Slot::Sharing,
            &plain,
            icons::GRID_FOUR,
            SHARING_HOVER[0],
            false,
            BarPress::ToggleShared,
        ),
        (
            "shared",
            Slot::Sharing,
            &on,
            icons::GRID_FOUR,
            SHARING_HOVER[1],
            true,
            BarPress::ToggleShared,
        ),
        (
            "gear",
            Slot::Settings,
            &plain,
            icons::GEAR,
            "Settings - every property of this drawing",
            false,
            BarPress::OpenSettings,
        ),
    ];
    for (row, slot, facts, glyph, hover, active, press) in rows {
        let button = button(slot, facts).expect(row);
        assert_eq!(
            (
                button.glyph,
                button.hover.as_ref(),
                button.active,
                button.press
            ),
            (glyph, hover, active, Some(press)),
            "{row}"
        );
        assert!(button.enabled && !button.support_accent, "{row}");
    }
}

/// Sharing stays in its slot when an anchor has no market time, disabled
/// and saying why, so the gear beside it never shifts.
#[test]
fn an_undated_object_greys_sharing_and_says_why() {
    let mut drawing = placed("trend-line");
    drawing.points[0].time_ms = None;
    let undated = facts(&drawing);
    assert!(!undated.shareable, "an anchor with no market time");
    assert!(button(Slot::Settings, &undated).is_some(), "the gear stays");
    let sharing = button(Slot::Sharing, &undated).expect("the slot stays");
    assert!(!sharing.enabled);
    assert_eq!(sharing.disabled_reason, UNSHAREABLE_REASON);
    let shareable = button(Slot::Sharing, &facts(&placed("trend-line"))).unwrap();
    assert!(shareable.enabled);
}

/// The author chip is an indicator in the support ink, naming the operator;
/// the pencil offers the tool again with the face arming gives it.
#[test]
fn the_author_chip_and_the_pencil_take_their_faces_from_the_facts() {
    let mut authored = facts(&placed("trend-line"));
    assert_eq!(
        button(Slot::Author, &authored),
        None,
        "the trader's own hand"
    );
    authored.author = Some("Claude Code (agent)".into());
    let chip = button(Slot::Author, &authored).unwrap();
    assert_eq!(chip.hover, "Placed by Claude Code (agent), not by you");
    assert!(chip.support_accent && chip.press.is_none());

    let brush = DrawingTool::by_id("brush").unwrap();
    let face = crate::arming::Tool::Drawing(brush)
        .draw_again(brush)
        .unwrap();
    let pencil = BarFacts::of(&placed("trend-line"), Some(face), false, false);
    let button = button(Slot::DrawAgain, &pencil).unwrap();
    assert_eq!(
        (
            button.glyph,
            button.hover.as_ref(),
            button.active,
            button.press
        ),
        (face.glyph, face.hover, true, Some(BarPress::DrawAgain))
    );
    assert_eq!(super::button(Slot::DrawAgain, &authored), None);
}

#[test]
fn the_host_painted_cells_are_not_icon_buttons() {
    let plain = facts(&placed("trend-line"));
    for slot in [
        Slot::Grip,
        Slot::Separator,
        Slot::Color,
        Slot::Width,
        Slot::GlyphSize,
        Slot::Delete,
    ] {
        assert_eq!(button(slot, &plain), None, "{slot:?}");
    }
}

/// Only a change to the object is an edit: the switches, a restyle and a
/// position edit; a press that opens or arms something is not.
#[test]
fn only_a_change_to_the_object_is_an_edit() {
    for (row, ask, edited) in [
        ("idle", BarAsk::default(), false),
        (
            "restyled",
            BarAsk {
                restyled: true,
                ..BarAsk::default()
            },
            true,
        ),
        (
            "shared",
            BarAsk {
                press: Some(BarPress::ToggleShared),
                ..BarAsk::default()
            },
            true,
        ),
        (
            "magnet",
            BarAsk {
                press: Some(BarPress::ToggleMagnet),
                ..BarAsk::default()
            },
            true,
        ),
        (
            "locked",
            BarAsk {
                press: Some(BarPress::ToggleLock),
                ..BarAsk::default()
            },
            false,
        ),
        (
            "duplicate",
            BarAsk {
                press: Some(BarPress::Duplicate),
                ..BarAsk::default()
            },
            false,
        ),
        (
            "ratio",
            BarAsk {
                position: Some(PositionAsk::Edit(
                    crate::position_edit::PositionEdit::Ratio(3.0),
                )),
                ..BarAsk::default()
            },
            true,
        ),
        (
            "default",
            BarAsk {
                position: Some(PositionAsk::Default(
                    crate::position_edit::PositionDefault::Save,
                )),
                ..BarAsk::default()
            },
            false,
        ),
    ] {
        assert_eq!(ask.edited(), edited, "{row}");
    }
}

/// The working copy's style and type size and this frame's switches land on
/// a copy; the object the pane holds is never written through.
#[test]
fn the_edit_lands_on_a_copy() {
    let note = placed("text");
    let mut style = note.style;
    style.width_px = 3.0;
    let ask = BarAsk {
        press: Some(BarPress::ToggleShared),
        restyled: true,
        ..BarAsk::default()
    };
    let size = note.tool.glyph_size(&note).unwrap();
    let edited = ask.applied_to(&note, style, Some(size.max));
    assert_eq!(edited.style, style);
    assert_eq!(edited.all_timeframes(), !note.all_timeframes());
    assert_eq!(edited.magnet, note.magnet);
    assert_eq!(edited.tool.glyph_size(&edited).unwrap().px, size.max);
    let magnet = BarAsk {
        press: Some(BarPress::ToggleMagnet),
        ..BarAsk::default()
    };
    assert_eq!(
        magnet.applied_to(&note, note.style, None).magnet,
        !note.magnet
    );
}

/// A locked plan refuses a ratio that would move its prices; the copy comes
/// back as it was rather than the edit failing the frame.
#[test]
fn a_refused_position_edit_leaves_the_copy() {
    let mut plan = placed("long-position");
    plan.locked = true;
    let ratio = BarAsk {
        position: Some(PositionAsk::Edit(
            crate::position_edit::PositionEdit::Ratio(5.0),
        )),
        ..BarAsk::default()
    };
    let edited = ratio.applied_to(&plan, plan.style, None);
    assert_eq!(edited.points, plan.points);
}

/// The armed pencil's own bar edits its preset, not an object: its pencil
/// (lit, the way to put it down), colour and width, and nothing that acts on
/// a placed object.
#[test]
fn the_pencil_preset_bar_offers_its_pencil_colour_and_width_only() {
    let brush = DrawingTool::by_id("brush").unwrap();
    let style = brush.default_style();
    let facts = BarFacts::preset(
        brush,
        style,
        crate::arming::Tool::Drawing(brush).draw_again(brush),
    );
    assert_eq!((facts.style, facts.tool_name), (style, brush.name()));
    assert_eq!(
        slots(capabilities(&facts)).as_slice(),
        &[
            Slot::Grip,
            Slot::DrawAgain,
            Slot::Separator,
            Slot::Color,
            Slot::Width
        ]
    );
    let pencil = button(Slot::DrawAgain, &facts).expect("the pencil is offered");
    assert!(pencil.active, "lit: its click puts the pencil down");
}

#[test]
fn the_bar_holds_at_most_its_ceiling_of_functional_slots() {
    // Its overflow is the gear. A "more" button would mean the bar had
    // stopped being a bar, and the ceiling exists to make that visible
    // in review rather than three PRs later. Every bar `capabilities` can
    // ask for: width and glyph size are one or the other, everything else
    // may come or go. The fullest is an assistant's pointer-anchored
    // object, author chip and all.
    let functional = (0..256_u16)
        .map(|bits| {
            let caps = Capabilities {
                stroke_width: bits & 1 != 0,
                // A position is drawn with strokes: it has no type size.
                glyph_size: bits & 1 == 0 && bits & 64 == 0,
                authored: bits & 2 != 0,
                settings: bits & 4 != 0,
                magnet: bits & 16 != 0,
                draw_again: bits & 32 != 0,
                preset: false,
                position: bits & 64 != 0,
                alarm: bits & 128 != 0,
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
    // goes back to the rail between them. Twelve: the alarm clock, which
    // replaced a second floating area under the bar. The ceiling is the
    // fullest bar today; a new slot has to argue past it here.
    const CEILING: usize = 12;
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
fn the_alarm_clock_is_offered_to_alert_targets_and_lit_by_their_alerts() {
    assert!(capabilities(&facts(&placed("trend-line"))).alarm);
    assert!(!capabilities(&facts(&placed("text"))).alarm);
    let mut bar = facts(&placed("trend-line"));
    for (count, lit, hover) in [
        (0, false, "Create alert"),
        (1, true, "1 alert on this drawing - click to edit"),
        (2, true, "2 alerts on this drawing - click to list them"),
    ] {
        bar.alarms = Some(count);
        let shown = button(Slot::Alarm, &bar).expect("an alert target");
        assert_eq!(shown.glyph, icons::ALARM, "{count}");
        assert_eq!(shown.active, lit, "{count}");
        assert_eq!(shown.hover, hover, "{count}");
        assert_eq!(shown.press, Some(BarPress::Alarm), "{count}");
    }
}
