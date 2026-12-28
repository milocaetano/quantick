use std::time::Instant;

use quantick_paper::plugin_api::notices::Message;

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
    assert_eq!(LockStrip::read(&notices, TzOffset::new(0)), None);
    for level in [Level::Info, Level::Warn, Level::Block] {
        let message = Message {
            from: "lock script",
            text: "Risk: too high".to_owned(),
            level,
        };
        notices.hear(message.clone(), now, 1_000);
        let once = LockStrip::read(&notices, TzOffset::new(0)).expect("one message");
        assert_eq!(once.from, "LOCK SCRIPT  00:00:01");
        assert_eq!((once.text.as_str(), once.level), ("Risk: too high", level));
        notices.hear(message, now, 2_000);
        let twice = LockStrip::read(&notices, TzOffset::new(0)).expect("one message");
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
}

#[test]
fn it_goes_below_what_hangs_over_it_and_past_what_does_not() {
    let pane = rect(0.0, 80.0, 1_400.0, 800.0);
    let banner = rect(500.0, 96.0, 900.0, 190.0);
    assert_eq!(place(pane, None, &[banner]), [420.0, 198.0, 560.0]);
    let popup = rect(520.0, 60.0, 880.0, 260.0);
    assert_eq!(place(pane, None, &[popup, banner])[1], 268.0);
    let aside = rect(1_000.0, 96.0, 1_300.0, 190.0);
    assert_eq!(place(pane, None, &[aside])[1], 88.0);
    let far_above = rect(500.0, 0.0, 900.0, 40.0);
    assert_eq!(place(pane, None, &[far_above])[1], 88.0);
}
