//! A press belongs to where the button went down. When its own frame already
//! left the hand further off than a click, it takes nothing at either place.

use quantick_engine::Side;
use quantick_trading::{Bracket, BracketTarget, EntryKind};
use rust_decimal::Decimal;

use super::cmd::HeldKeys;
use super::entry_click_tests::{HOLD, IDLE, PRESS, RELEASE, Wrong};
use super::entry_press_tests::hands;
use super::geometry::{
    CLICK_TRAVEL_PX, Point, PriceAxis, bracket_handle_rect, clamp_tag_center, close_button_rect,
};
use super::gesture::{ChartCommand, ChartFrame, ClickPass, PaperDrag};
use super::tests::{LinearAxis, chart, frame, marked_account, print};
use super::{Desk, PaperAccount};
use crate::account::Leg;
use crate::scratch::ScratchDir;

/// The press and the release in one frame.
const WHOLE: [bool; 3] = [true, false, true];

/// What a press on a target asks for, or the line it takes in the hand.
type Taken = (Option<ChartCommand>, PaperDrag);

/// One thing a press can take: its name, its place and what a press on it does.
type Target = (&'static str, Point, Taken);

/// A long from 100 and a limit resting at 95 with its stop at 93, and one of
/// each thing a press can take there.
fn targets(dir: &ScratchDir) -> (PaperAccount, Vec<Target>) {
    let mut account = marked_account(dir);
    let mut desk = Desk::default();
    let env = desk.account_env(&account, Side::Buy, Decimal::from(100));
    assert!(account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env));
    account.on_trade(&print(1, 100));
    assert!(account.venue().position().is_some(), "the long filled");
    desk.ticket.stop_offset_text = "2".to_owned();
    let placed = desk.place_resting(&mut account, Side::Buy, EntryKind::Limit, 95.0);
    assert_eq!(placed, Ok(true));
    let id = account.working_orders()[0].id;

    let right = chart().right();
    let row = |price| clamp_tag_center(LinearAxis.y(price), 0.0, 400.0);
    let cross = |price| close_button_rect(right, row(price)).center();
    let clear = ChartCommand::AmendLeg {
        owner: BracketTarget::Order(id),
        leg: Leg::StopLoss,
        price: None,
    };
    let pulled = PaperDrag::CreateLeg {
        owner: BracketTarget::Position,
        leg: Leg::StopLoss,
    };
    let targets = vec![
        (
            "the position's cross",
            cross(100.0),
            (Some(ChartCommand::ClosePosition), PaperDrag::None),
        ),
        (
            "the order's cross",
            cross(95.0),
            (Some(ChartCommand::CancelOrder(id)), PaperDrag::None),
        ),
        (
            "the stop's cross",
            cross(93.0),
            (Some(clear), PaperDrag::None),
        ),
        (
            "the position's stop handle",
            bracket_handle_rect(right, row(100.0), false).center(),
            (None, pulled),
        ),
        (
            "the order's line",
            Point::new(400.0, LinearAxis.y(95.0)),
            (None, PaperDrag::Order(id)),
        ),
    ];
    (account, targets)
}

/// `frame` with its hand at `at`, the button having gone down at `from` in it.
fn moved(frame: ChartFrame, from: Point, at: Point) -> ChartFrame {
    ChartFrame {
        pointer: Some(at),
        click: ClickPass {
            pressed_at: frame.primary_pressed.then_some(from),
            ..ClickPass::default()
        },
        ..frame
    }
}

/// What a hand may hold when the button goes down: nothing, either key, or
/// either side armed.
fn held() -> impl Iterator<Item = (Desk, HeldKeys)> {
    let bare = (Desk::default(), HeldKeys::default());
    let hands = hands().into_iter();
    std::iter::once(bare).chain(hands.map(|hand| (hand.desk(), hand.frame(IDLE).keys)))
}

/// A flick within the press's frame, onto a target or off it, from the plot and
/// from the price axis, held after or let go at once, with either key held,
/// either side armed or a bare hand: it cancels, closes, places and grabs
/// nothing, and the ticket stays armed.
#[test]
fn a_flick_within_the_press_frame_takes_nothing() {
    let mut wrong = Wrong::default();
    let dir = ScratchDir::new("strayed-press");
    let (account, targets) = targets(&dir);
    for (desk, keys) in held() {
        let armed = desk.armed;
        for (what, target, _) in &targets {
            let beside = [
                Point::new(chart().right() + 3.0, target.y),
                Point::new(200.0, 330.0),
                Point::new(target.x, target.y + CLICK_TRAVEL_PX + 20.0),
            ];
            for (from, to) in beside
                .into_iter()
                .flat_map(|at| [(at, *target), (*target, at)])
            {
                for buttons in [&[IDLE, PRESS, HOLD, RELEASE][..], &[IDLE, WHOLE, IDLE]] {
                    let mut desk = desk.clone();
                    for button in buttons {
                        let [pressed, down, released] = *button;
                        let still = ChartFrame {
                            primary_down: down,
                            primary_released: released,
                            keys,
                            ..frame(from, false, pressed)
                        };
                        let at = if *button == IDLE { from } else { to };
                        let axis = Some(&LinearAxis as &dyn PriceAxis);
                        let told = desk.handle_input(&account, &moved(still, from, at), axis);
                        let got = (told.command, desk.gesture.drag, desk.armed);
                        let row = format!("{keys:?}, {what}, {from:?} to {to:?}: {button:?}");
                        wrong.check(&got, &(None, PaperDrag::None, armed), &row);
                    }
                }
            }
        }
    }
    wrong.none();
}

/// The same targets under a press that stays within a click of where it went
/// down: a bare hand takes each as ever, and a control is taken whatever the
/// hand holds.
#[test]
fn a_press_that_stays_takes_what_it_went_down_on() {
    let mut wrong = Wrong::default();
    let dir = ScratchDir::new("still-press");
    let (account, targets) = targets(&dir);
    for (index, (desk, keys)) in held().enumerate() {
        for (what, target, taken) in &targets {
            // An entry in the hand outranks a line, never a control.
            if index > 0 && matches!(taken.1, PaperDrag::Order(_)) {
                continue;
            }
            for travel in [0.0, CLICK_TRAVEL_PX] {
                let mut desk = desk.clone();
                let press = ChartFrame {
                    primary_down: true,
                    keys,
                    ..frame(*target, false, true)
                };
                let at = Point::new(target.x - travel, target.y);
                let press = moved(press, *target, at);
                let told = desk.handle_input(&account, &press, Some(&LinearAxis));
                let got = (told.command, desk.gesture.drag);
                let row = format!("{keys:?} {:?}, {what}, {travel} px off", desk.armed);
                wrong.check(&got, taken, &row);
            }
        }
    }
    wrong.none();
}

/// A press on the plot that stays still sends the entry its label showed before
/// the button went down: that side, kind, price, size and protection. An armed
/// ticket has no label and rests at the pressed price.
#[test]
fn a_still_press_rests_the_order_its_label_showed() {
    let mut wrong = Wrong::default();
    for hand in hands() {
        for travel in [0.0, CLICK_TRAVEL_PX] {
            let dir = ScratchDir::new("still-press-label");
            let mut account = marked_account(&dir);
            let mut desk = hand.desk();
            desk.ticket.stop_offset_text = "5".to_owned();
            let mut label = None;
            let mut sent = Vec::new();
            for button in [IDLE, PRESS, HOLD, RELEASE] {
                let still = hand.frame(button);
                let from = Point::new(400.0, hand.y);
                let at = Point::new(400.0, hand.y + if button == IDLE { 0.0 } else { travel });
                let told = desk.handle_input(&account, &moved(still, from, at), Some(&LinearAxis));
                sent.extend(told.command);
                if button == IDLE {
                    label = desk.gesture.cmd_preview;
                }
            }
            let row = format!("{hand:?}, {travel} px off");
            wrong.check(&sent, &vec![hand.order()], &row);
            for command in sent {
                wrong.check(&desk.carry_out(&mut account, command), &Ok(()), &row);
            }
            wrong.check(&label.is_none(), &hand.armed, &format!("{row}: the label"));
            let resting = account.working_orders();
            wrong.check(&resting.len(), &1, &row);
            let (Some(order), Some(label)) = (resting.first(), label) else {
                continue;
            };
            let got = (order.side, order.kind, order.price);
            wrong.check(&got, &(label.side, label.kind, Some(label.price)), &row);
            let got = (Some(order.quantity), order.bracket);
            wrong.check(&got, &(label.quantity, label.bracket), &row);
        }
    }
    wrong.none();
}
