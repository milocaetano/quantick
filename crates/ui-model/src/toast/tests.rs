use super::*;
use crate::Model as _;
use quantick_chart_interaction::pane::PaneSide;
const MS: i128 = 1_000_000;
fn note(state: &mut State, message: &'static str, now: i128) {
    assert_eq!(
        Model::update(
            state,
            Intent::Note {
                message: message.into(),
                now
            }
        ),
        Effects::default()
    );
}
fn undo_note(state: &mut State, message: &'static str, now: i128) {
    assert_eq!(
        Model::update(
            state,
            Intent::NoteWithUndo {
                message: message.into(),
                now,
                panes: vec![(0, Default::default())],
            }
        ),
        Effects::default()
    );
}
fn tick(state: &mut State, now: i128) {
    assert_eq!(Model::update(state, Intent::Tick(now)), Effects::default());
}

#[test]
fn a_toast_expires_after_the_undo_window() {
    let mut surface = State::default();
    let shown = 0;
    note(&mut surface, "Workspace saved.", shown);
    assert_eq!(surface.message(), Some("Workspace saved."));

    tick(&mut surface, shown + (WINDOW - MS));
    assert_eq!(
        surface.message(),
        Some("Workspace saved."),
        "still inside the window"
    );

    tick(&mut surface, shown + WINDOW);
    assert_eq!(surface.message(), None, "the window closed on the boundary");
}

#[test]
fn a_plain_message_waits_behind_a_live_undo() {
    let mut surface = State::default();
    let shown = 0;
    undo_note(&mut surface, "Trend line deleted.", shown);

    note(&mut surface, "SIM: stop filled.", shown + (2_000 * MS));
    assert_eq!(
        surface.message(),
        Some("Trend line deleted."),
        "the way back stays on screen"
    );
    assert!(surface.offers_undo(), "and so does its button");

    // Once the undo window closes, the held message takes the slot — and
    // starts its own eight seconds from here, not from when it was raised.
    let expired = shown + WINDOW;
    tick(&mut surface, expired);
    assert_eq!(surface.message(), Some("SIM: stop filled."));
    assert!(!surface.offers_undo());

    tick(&mut surface, expired + (WINDOW - MS));
    assert_eq!(
        surface.message(),
        Some("SIM: stop filled."),
        "it gets a full window of its own, not the remainder of another's"
    );
}

#[test]
fn a_spent_undo_defers_nothing() {
    let mut surface = State::default();
    let shown = 0;
    undo_note(&mut surface, "Trend line deleted.", shown);
    note(&mut surface, "Workspace saved.", shown + WINDOW);
    assert_eq!(surface.message(), Some("Workspace saved."));
    assert!(!surface.offers_undo());
}

#[test]
fn a_newer_undo_takes_the_slot_and_the_queue_with_it() {
    let mut surface = State::default();
    let shown = 0;
    undo_note(&mut surface, "Trend line deleted.", shown);
    note(&mut surface, "SIM: stop filled.", shown + (1_000 * MS));
    undo_note(&mut surface, "Rectangle deleted.", shown + (2_000 * MS));
    assert_eq!(surface.message(), Some("Rectangle deleted."));

    tick(&mut surface, shown + (2_000 * MS) + WINDOW);
    assert_eq!(
        surface.message(),
        None,
        "the held message went with the slot it was waiting for"
    );
}

#[test]
fn migration_preserves_state_and_effects() {
    let mut state = State::default();
    undo_note(&mut state, "delete", 0);
    note(&mut state, "old", MS);
    note(&mut state, "latest", 2 * MS);
    assert_eq!(
        Model::update(&mut state, Intent::Undo),
        Effects { undo_drawing: vec![(0, Default::default())] }
    );
    assert_eq!(state.message(), None, "Undo does not eagerly promote");
    tick(&mut state, WINDOW);
    assert_eq!(state.message(), Some("latest"));
    assert_eq!(state.pending.as_ref().unwrap().shown_at, WINDOW);
    tick(&mut state, 2 * WINDOW - 1);
    assert_eq!(state.message(), Some("latest"));
    tick(&mut state, 2 * WINDOW);
    assert_eq!(state.message(), None);
}

#[test]
fn late_plain_notice_preserves_the_deferred_slot_after_expiry_or_undo() {
    for used in [false, true] {
        let mut state = State::default();
        undo_note(&mut state, "delete", 0);
        note(&mut state, "held", MS);
        if used {
            assert!(!Model::update(&mut state, Intent::Undo).undo_drawing.is_empty());
        }
        note(&mut state, "late", WINDOW);
        tick(&mut state, WINDOW);
        assert_eq!(state.message(), Some("late"));
        tick(&mut state, 2 * WINDOW);
        assert_eq!(state.message(), Some("held"));
        assert_eq!(state.pending.as_ref().unwrap().shown_at, 2 * WINDOW);
    }
}

#[test]
fn earlier_time_has_zero_age_without_rebasing_the_deadline() {
    let mut state = State::default();
    note(&mut state, "plain", 0);
    tick(&mut state, -MS);
    assert_eq!(state.message(), Some("plain"));
    tick(&mut state, WINDOW);
    assert_eq!(state.message(), None);
}

#[test]
fn settlement_pick_keeps_the_watched_message_and_names_the_first_background_market() {
    type Row = (&'static str, Vec<(usize, &'static str, &'static str)>, Option<&'static str>, Option<&'static str>);
    let rows: Vec<Row> = vec![
        ("nothing settled", vec![], None, None),
        ("watched alone", vec![(1, "BTCUSDT", "SIM: flat")], Some("SIM: flat"), None),
        (
            "background alone names its market",
            vec![(0, "ETHUSDT", "SIM: stop filled")],
            None,
            Some("ETHUSDT · SIM: stop filled"),
        ),
        (
            "both kept apart",
            vec![(0, "ETHUSDT", "SIM: a"), (1, "BTCUSDT", "SIM: b")],
            Some("SIM: b"),
            Some("ETHUSDT · SIM: a"),
        ),
        (
            "first background wins",
            vec![(0, "ETHUSDT", "SIM: a"), (2, "SOLUSDT", "SIM: c")],
            None,
            Some("ETHUSDT · SIM: a"),
        ),
    ];
    // The watched tab warns, the others only tell: neither takes the other's kind.
    let kind = |index| if index == 1 { ToastKind::PressAgain } else { ToastKind::Note };
    for (name, settled, watched, background) in rows {
        let mut drained = 0;
        let iter = settled.iter().map(|&(index, symbol, message)| {
            drained += 1;
            let words = message.to_owned();
            (index, symbol, AccountNotice { kind: kind(index), words })
        });
        let (got_watched, got_background) = pick_settlement(1, iter);
        let said = |index, words: Option<&str>| words.map(|words| (kind(index), words.to_owned()));
        let got = |notice: Option<AccountNotice>| notice.map(|notice| (notice.kind, notice.words));
        assert_eq!(got(got_watched), said(1, watched), "{name}: watched");
        assert_eq!(got(got_background), said(0, background), "{name}: background");
        assert_eq!(drained, settled.len(), "{name}: every tab is settled");
    }
}

/// The click carries its own target: the panes the offer was raised for, and
/// nothing once the offer expired, was replaced or was taken.
#[test]
fn the_undo_carries_the_panes_of_the_offer_that_is_showing() {
    let panes: Panes = vec![(3, PaneSide::Time(0)), (4, PaneSide::Flow)];
    let raise = |state: &mut State, panes: Panes, now| {
        Model::update(
            state,
            Intent::NoteWithUndo {
                message: "deleted".into(),
                now,
                panes,
            },
        );
    };
    let mut state = State::default();
    raise(&mut state, panes.clone(), 0);
    assert_eq!(Model::update(&mut state, Intent::Undo).undo_drawing, panes);
    assert!(Model::update(&mut state, Intent::Undo).undo_drawing.is_empty());

    raise(&mut state, panes.clone(), 0);
    tick(&mut state, WINDOW);
    assert!(Model::update(&mut state, Intent::Undo).undo_drawing.is_empty());

    raise(&mut state, panes, 0);
    raise(&mut state, vec![(5, PaneSide::Flow)], MS);
    assert_eq!(
        Model::update(&mut state, Intent::Undo).undo_drawing,
        vec![(5, PaneSide::Flow)],
        "a newer offer replaces the older one's panes"
    );
}

#[test]
fn only_a_toast_with_something_to_press_takes_the_pointer() {
    let mut state = State::default();
    note(&mut state, "Saved.", 0);
    assert!(!state.takes_pointer());
    undo_note(&mut state, "Line deleted.", 0);
    assert!(state.takes_pointer());
}

/// A warning takes the slot at once, with what waited, and holds it as long as
/// any toast.
#[test]
fn a_warning_covers_an_undo_and_lasts_one_window() {
    let mut state = State::default();
    undo_note(&mut state, "Line deleted.", 0);
    note(&mut state, "SIM: waiting", MS);
    let message = "REAL: press again".into();
    Model::update(&mut state, Intent::Warn { message, now: 2 * MS });
    assert_eq!(state.shown(), Some((ToastKind::PressAgain, "REAL: press again")));
    assert!(!state.offers_undo());
    tick(&mut state, WINDOW + MS);
    assert_eq!(state.message(), Some("REAL: press again"));
    tick(&mut state, WINDOW + 2 * MS);
    assert_eq!(state.message(), None, "what waited is gone too");
}

#[test]
fn an_appended_sentence_keeps_the_undo_on_offer() {
    let mut surface = State::default();
    let append = |surface: &mut State, now| {
        let message = "1 alert removed.".to_owned();
        Model::update(surface, Intent::Append { message, now });
    };
    undo_note(&mut surface, "Ray deleted.", 0);
    append(&mut surface, MS);
    assert_eq!(surface.message(), Some("Ray deleted. 1 alert removed."));
    assert!(surface.offers_undo());
    tick(&mut surface, WINDOW);
    append(&mut surface, WINDOW);
    assert_eq!(surface.message(), Some("1 alert removed."));
    assert!(!surface.offers_undo());
}
