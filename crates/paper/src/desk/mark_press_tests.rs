//! A mark never takes a click an order wants, and its click sends nothing.

use super::*;
use crate::PaperAccount;
use crate::desk::tests::{LinearAxis, frame, held, marked_account};
use crate::desk::{ArmedPlacement, ChartCommand, ClickPass, Desk, InputOutcome};
use crate::scratch::ScratchDir;
use quantick_engine::Side;
use quantick_trading::EntryKind;

/// The mark stands at price 90, far from the 100 market.
const AT: Point = Point { x: 700.0, y: 300.0 };

fn marked_desk() -> Desk {
    let mut desk = Desk::default();
    let rect = Bounds::from_min_max(Point::new(600.0, 294.0), Point::new(800.0, 306.0));
    let (screen, press) = ("plugin".to_owned(), "look".to_owned());
    let targets = vec![MarkTarget {
        rect,
        screen,
        press,
    }];
    desk.gesture
        .marks
        .show(frame(AT, false, false).aim_area, targets);
    desk
}

fn pass(desk: &mut Desk, account: &PaperAccount, frame: ChartFrame) -> InputOutcome {
    desk.handle_input(account, &frame, Some(&LinearAxis))
}

/// A press and its release at `AT`, with `change` made to both frames.
fn click(
    desk: &mut Desk,
    account: &PaperAccount,
    change: impl Fn(ChartFrame) -> ChartFrame,
) -> (Vec<InputOutcome>, Vec<MarkTarget>) {
    let frames = [frame(AT, false, true), held(AT, false, true)];
    let outcomes = frames.map(|f| pass(desk, account, change(f))).to_vec();
    (outcomes, std::mem::take(&mut desk.gesture.marks.clicked))
}

#[test]
fn a_free_mark_takes_the_click_and_sends_nothing() {
    let dir = ScratchDir::new("mark-free");
    let account = marked_account(&dir);
    let mut desk = marked_desk();
    let (outcomes, clicked) = click(&mut desk, &account, |f| f);
    assert_eq!(clicked.len(), 1, "{clicked:?}");
    assert!(outcomes.iter().all(|o| o.command.is_none()), "{outcomes:?}");
    assert!(!outcomes[0].owned, "a press there still pans");
    assert!(outcomes[1].owned, "the click is not the chart's too");
    // egui counts a double click from the first release, not its press.
    let mut drifted = marked_desk();
    let up = Point {
        y: AT.y + 4.0,
        ..AT
    };
    let on = Point {
        y: AT.y + 8.0,
        ..AT
    };
    pass(&mut drifted, &account, frame(AT, false, true));
    pass(&mut drifted, &account, held(up, false, true));
    drifted
        .gesture
        .marks
        .show(frame(AT, false, false).aim_area, Vec::new());
    pass(&mut drifted, &account, frame(on, false, true));
    pass(&mut drifted, &account, held(on, false, true));
    assert!(drifted.gesture.marks.took);
    // Another window of the tab hears the same desk between press and release.
    let mut two = marked_desk();
    pass(&mut two, &account, frame(AT, false, true));
    let away = ChartFrame {
        pointer: None,
        primary_down: false,
        ..frame(AT, false, false)
    };
    pass(&mut two, &account, away);
    pass(&mut two, &account, held(AT, false, true));
    assert_eq!(std::mem::take(&mut two.gesture.marks.clicked).len(), 1);
    // Each click is one step, however fast.
    let (_, next) = click(&mut desk, &account, |f| f);
    assert!(next.len() == 1 && desk.gesture.marks.took, "{next:?}");
    let barred = |f: ChartFrame| ChartFrame {
        click: ClickPass {
            barred: true,
            ..f.click
        },
        ..f
    };
    let (_, barred_click) = click(&mut desk, &account, barred);
    assert!(barred_click.is_empty(), "{barred_click:?}");
    // The next click may miss the mark and still be a double click to egui.
    desk.gesture
        .marks
        .show(frame(AT, false, false).aim_area, Vec::new());
    click(&mut desk, &account, |f| f);
    assert!(!desk.gesture.marks.took, "no mark's click came before it");
    let mut desk = marked_desk();
    click(&mut desk, &account, |f| f);
    desk.gesture
        .marks
        .show(frame(AT, false, false).aim_area, Vec::new());
    let (outcomes, missed) = click(&mut desk, &account, |f| f);
    assert!(missed.is_empty() && desk.gesture.marks.took);
    assert!(!outcomes[1].owned, "it is the chart's click all the same");
}

#[test]
fn an_order_always_wins_the_click() {
    let dir = ScratchDir::new("mark-orders");
    let mut account = marked_account(&dir);

    let mut armed = marked_desk();
    armed.armed = Some(ArmedPlacement {
        side: Side::Buy,
        kind: EntryKind::Limit,
    });
    let (outcomes, clicked) = click(&mut armed, &account, |f| f);
    assert!(clicked.is_empty(), "an armed entry: {clicked:?}");
    assert!(
        outcomes
            .iter()
            .any(|o| matches!(o.command, Some(ChartCommand::PlaceArmed { .. }))),
        "and it places: {outcomes:?}"
    );

    let keyed = |f: ChartFrame| ChartFrame {
        keys: crate::desk::HeldKeys {
            shift: true,
            ..f.keys
        },
        ..f
    };
    let (_, clicked) = click(&mut marked_desk(), &account, keyed);
    assert!(clicked.is_empty(), "a held buy or sell key: {clicked:?}");

    let mut desk = marked_desk();
    let order = ChartCommand::PlaceResting {
        side: Side::Buy,
        kind: EntryKind::Limit,
        raw_price: 90.0,
    };
    desk.carry_out(&mut account, order)
        .expect("the limit rests");
    // The line, its label and its cross all stand on the order's row.
    for x in [100.0, 700.0, 780.0] {
        let at = Point::new(x, AT.y);
        assert!(
            desk.holds_press(&account, &frame(at, false, true), Some(&LinearAxis)),
            "x {x}"
        );
    }
    let (_, clicked) = click(&mut desk, &account, |f| f);
    assert!(clicked.is_empty(), "over an order's line: {clicked:?}");
}

#[test]
fn a_drag_from_a_mark_is_never_a_press() {
    let dir = ScratchDir::new("mark-drag");
    let account = marked_account(&dir);
    let mut desk = marked_desk();
    pass(&mut desk, &account, frame(AT, false, true));
    // Away and back again, the button down all along.
    for at in [Point::new(AT.x, AT.y - 40.0), AT] {
        assert!(!pass(&mut desk, &account, held(at, true, false)).owned);
    }
    let release = pass(&mut desk, &account, held(AT, false, true));
    assert!(!release.owned && release.command.is_none());
    assert!(desk.gesture.marks.clicked.is_empty());
}
