use std::time::Instant;

use quantick_appearance::scene::testkit::FixedMeasure;
use quantick_appearance::scene::texts;
use quantick_paper::plugin_api::notices::Message;
use quantick_paper::trading_lock::{LockHandle, LockRules, TradingLock};
use quantick_session::lock_notices::pause_question;

use super::*;

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> PixelRect {
    PixelRect {
        left,
        right,
        top,
        bottom,
    }
}

#[test]
fn the_strip_names_who_when_and_how_often() {
    let mut notices = LockNotices::default();
    let now = Instant::now();
    notices.tick("WINX", None, now);
    assert_eq!(LockStrip::read(&notices, TzOffset::new(0), false), None);
    for level in [Level::Info, Level::Warn, Level::Block] {
        let message = Message {
            from: "lock script",
            text: "Risk: too high".to_owned(),
            level,
        };
        notices.hear(message.clone(), now, 1_000);
        let once = LockStrip::read(&notices, TzOffset::new(0), false).expect("one message");
        assert_eq!(once.from, "LOCK SCRIPT  00:00:01");
        assert_eq!((once.text.as_str(), once.level), ("Risk: too high", level));
        notices.hear(message, now, 2_000);
        let twice = LockStrip::read(&notices, TzOffset::new(0), false).expect("one message");
        assert_eq!(twice.from, "LOCK SCRIPT  00:00:02  ×2");
    }
}

#[test]
fn a_wide_pane_puts_it_beside_the_cards_room_whether_the_card_is_up_or_not() {
    let pane = rect(100.0, 80.0, 1_500.0, 800.0);
    let card = rect(108.0, 88.0, 380.0, 150.0);
    let free = place(pane, None, &[]);
    assert_eq!(free, [520.0, 88.0, 560.0], "centred");
    assert_eq!(place(pane, Some(card), &[]), free);
    // A middling pane: pushed right of the room, not wider than what is left.
    let pane = rect(0.0, 80.0, 700.0, 800.0);
    assert_eq!(place(pane, None, &[]), [328.0, 88.0, 364.0]);
}

#[test]
fn a_narrow_pane_puts_it_under_the_card_and_keeps_it_inside() {
    let pane = rect(100.0, 80.0, 500.0, 800.0);
    assert_eq!(place(pane, None, &[]), [108.0, 88.0, 384.0]);
    let card = rect(108.0, 88.0, 380.0, 150.0);
    assert_eq!(place(pane, Some(card), &[]), [108.0, 158.0, 384.0]);
    // A card wider than its room in a wide pane.
    let pane = rect(0.0, 80.0, 1_400.0, 800.0);
    let card = rect(8.0, 88.0, 420.0, 150.0);
    assert_eq!(place(pane, Some(card), &[]), [8.0, 158.0, 560.0]);
    // The card stands on another chart: beside this one, or below it.
    for card in [
        rect(1_408.0, 88.0, 1_680.0, 150.0),
        rect(8.0, 808.0, 420.0, 870.0),
    ] {
        assert_eq!(place(pane, Some(card), &[]), place(pane, None, &[]));
    }
}

#[test]
fn it_goes_below_what_hangs_over_it_and_past_what_does_not() {
    let pane = rect(0.0, 80.0, 1_400.0, 800.0);
    let banner = rect(500.0, 96.0, 900.0, 190.0);
    assert_eq!(place(pane, None, &[banner]), [420.0, 198.0, 560.0]);
    let popup = rect(520.0, 60.0, 880.0, 260.0);
    assert_eq!(place(pane, None, &[popup, banner])[1], 268.0);
    let narrow = rect(0.0, 80.0, 500.0, 800.0);
    let legend = rect(8.0, 88.0, 200.0, 140.0);
    assert_eq!(place(narrow, None, &[legend]), [8.0, 148.0, 484.0]);
    let aside = rect(1_000.0, 96.0, 1_300.0, 190.0);
    assert_eq!(place(pane, None, &[aside])[1], 88.0);
    let far_above = rect(500.0, 0.0, 900.0, 40.0);
    assert_eq!(place(pane, None, &[far_above])[1], 88.0);
}

/// The words of `text` at `level` on a pane 400 wide, and the scene.
fn painted(text: &str, level: Level, theme: &ResolvedTheme) -> (Vec<String>, Vec<ScenePrim>) {
    let strip = LockStrip {
        from: "LOCK SCRIPT  14:03:22".to_owned(),
        text: text.to_owned(),
        level,
        asks: None,
    };
    let around = Around {
        pane: Some(rect(0.0, 80.0, 400.0, 800.0)),
        ..Around::default()
    };
    let laid = strip.scene(&around, theme, &FixedMeasure);
    let prims = laid.expect("a pane").prims;
    (texts(&prims).map(str::to_owned).collect(), prims)
}

#[test]
fn a_long_sentence_wraps_inside_the_card_and_keeps_every_word_to_its_last_line() {
    let theme = ResolvedTheme::bundled(true);
    let (said, _) = painted("Risk: too high", Level::Block, theme);
    assert_eq!(said, ["LOCK SCRIPT  14:03:22", "Risk: too high"]);
    let long = "a word and ".repeat(40);
    let (said, prims) = painted(&long, Level::Block, theme);
    assert_eq!(said.len(), 1 + MAX_LINES);
    let words = |text: &str| text.split_whitespace().count();
    assert_eq!(said[1..].iter().map(|line| words(line)).sum::<usize>(), 120);
    let ScenePrim::Plate([left, top, right, bottom], ..) = prims[0] else {
        panic!("{:?}", prims[0]);
    };
    for prim in &prims[2..] {
        let ScenePrim::FittedText(run, room) = prim else {
            panic!("{prim:?}");
        };
        let [x, y] = run.at;
        assert!(x > left && x + room <= right && y > top && y < bottom);
    }
}

#[test]
fn each_level_has_an_edge_of_its_own() {
    let theme = ResolvedTheme::bundled(true);
    let edge = |level| match &painted("no", level, theme).1[1] {
        ScenePrim::Rect(.., ink) => *ink,
        other => panic!("{other:?}"),
    };
    let [info, warn, block] = [Level::Info, Level::Warn, Level::Block].map(edge);
    assert!(info != warn && warn != block && info != block);
}

/// A strip with the pause question on it, `broker` or not.
fn asking(broker: bool) -> LockStrip {
    let mut notices = LockNotices::default();
    let now = Instant::now();
    let day = LockHandle::new(TradingLock::new(LockRules::default(), None));
    notices.tick("WINX", Some(&day), now);
    assert!(notices.ask(pause_question(), now));
    LockStrip::read(&notices, TzOffset::new(0), broker).expect("it asks")
}

#[test]
fn a_question_has_two_buttons_inside_the_card_and_says_what_a_yes_does() {
    let theme = ResolvedTheme::bundled(true);
    for (width, broker) in [(1_400.0, false), (400.0, false), (240.0, true)] {
        let strip = asking(broker);
        let mut around = Around {
            pane: Some(rect(0.0, 80.0, width, 800.0)),
            ..Around::default()
        };
        let laid = strip.scene(&around, theme, &FixedMeasure).expect("a pane");
        let note = "30 s · Pause: no new entries for 15 min";
        let (yes, note) = if broker {
            ("Pause (simulator only)", format!("Simulator only · {note}"))
        } else {
            ("Pause", note.to_owned())
        };
        let said: Vec<_> = texts(&laid.prims).collect();
        for words in [
            "LOCK SCRIPT",
            "Pause for 15 minutes?",
            &note,
            yes,
            "Not now",
        ] {
            assert!(said.contains(&words), "{words}: {said:?}");
        }
        let [left, top, right, bottom] = laid.card;
        let [yes, no] = laid.buttons.expect("two");
        assert!(yes[0] > left && yes[2] < no[0] && no[2] < right, "{laid:?}");
        assert!(
            yes[1] > top && yes[1] == no[1] && no[3] < bottom,
            "{laid:?}"
        );
        around.pointer = Some([yes[0] + 1.0, yes[1] + 1.0]);
        let lit = strip.scene(&around, theme, &FixedMeasure).expect("a pane");
        assert_eq!((lit.card, lit.buttons), (laid.card, laid.buttons));
        assert_ne!(lit.prims, laid.prims, "the one under the pointer is lit");
        assert!(laid.is_over(around.pointer), "on the frame they come up");
        assert!(!laid.is_over(Some([left + 1.0, top + 1.0])) && !laid.is_over(None));
    }
}

#[test]
fn a_low_chart_takes_the_lines_it_has_room_for() {
    let theme = ResolvedTheme::bundled(true);
    let strip = LockStrip {
        from: "LOCK SCRIPT  14:03:22".to_owned(),
        text: "a word and ".repeat(40),
        level: Level::Block,
        asks: None,
    };
    let lines = |height: f32| {
        let around = Around {
            pane: Some(rect(0.0, 80.0, 400.0, 80.0 + height)),
            ..Around::default()
        };
        let laid = strip.scene(&around, theme, &FixedMeasure).expect("a pane");
        let bottom = laid.card[3];
        let lines = texts(&laid.prims).count() - 1;
        assert!(lines == 1 || bottom <= 80.0 + height, "{height}: {bottom}");
        lines
    };
    assert_eq!(lines(600.0), MAX_LINES);
    let low: Vec<_> = (30..130).map(|height| lines(height as f32)).collect();
    assert!(low.is_sorted() && low[0] == 1 && low.contains(&2) && low.contains(&3));
    let both = LockStrip {
        text: strip.text.clone(),
        ..asking(false)
    };
    let around = Around {
        pane: Some(rect(0.0, 80.0, 400.0, 200.0)),
        ..Around::default()
    };
    let laid = both.scene(&around, theme, &FixedMeasure).expect("a pane");
    assert!(laid.card[3] <= 200.0 && laid.buttons.is_some(), "{laid:?}");
}
