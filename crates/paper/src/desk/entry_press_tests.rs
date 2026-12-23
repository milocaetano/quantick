//! The press on an entry fixes its side, kind, price and size: whatever moves
//! before the release, the click sends that order or none, and says why.

use quantick_engine::Side;
use quantick_engine::civil::CivilDate;
use quantick_trading::{EntryKind, TradeMode};
use rust_decimal::Decimal;

use super::cmd::{CmdEntryKind, HeldKeys};
use super::entry_click_tests::{HOLD, IDLE, PRESS, RELEASE, Wrong};
use super::geometry::{CLICK_TRAVEL_PX, Point, PriceAxis};
use super::gesture::{ArmedPlacement, ChartCommand, ChartFrame, ClickPass, ClickRefusal};
use super::tests::{LinearAxis, frame, marked_account, print};
use super::{Desk, PaperAccount};
use crate::scratch::ScratchDir;
use crate::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};

/// One entry the hand can press, its row on [`LinearAxis`] and its price, with
/// the market at 100.
#[derive(Debug, Clone, Copy)]
pub(super) struct Hand {
    pub(super) armed: bool,
    pub(super) side: Side,
    pub(super) kind: EntryKind,
    pub(super) y: f32,
    pub(super) price: i64,
    /// A market past the price.
    past: i64,
}

pub(super) fn hands() -> Vec<Hand> {
    let mut hands = Vec::new();
    for armed in [false, true] {
        for (side, kind) in [
            (Side::Buy, EntryKind::Limit),
            (Side::Buy, EntryKind::Stop),
            (Side::Sell, EntryKind::Limit),
            (Side::Sell, EntryKind::Stop),
        ] {
            let above = (side == Side::Buy) == (kind == EntryKind::Stop);
            let (y, price, past) = if above {
                (100.0, 110, 115)
            } else {
                (300.0, 90, 85)
            };
            hands.push(Hand {
                armed,
                side,
                kind,
                y,
                price,
                past,
            });
        }
    }
    hands
}

impl Hand {
    pub(super) fn desk(self) -> Desk {
        let mut desk = Desk {
            armed: self.armed.then_some(self.ticket()),
            ..Desk::default()
        };
        desk.ticket.qty_text = "3".to_owned();
        desk
    }

    fn ticket(self) -> ArmedPlacement {
        ArmedPlacement {
            side: self.side,
            kind: self.kind,
        }
    }

    pub(super) fn frame(self, [pressed, down, released]: [bool; 3]) -> ChartFrame {
        ChartFrame {
            primary_down: down,
            primary_released: released,
            keys: HeldKeys {
                shift: !self.armed && self.side == Side::Buy,
                alt: !self.armed && self.side == Side::Sell,
                ..HeldKeys::default()
            },
            ..frame(Point::new(400.0, self.y), false, pressed)
        }
    }

    /// The order the label said at the press.
    pub(super) fn order(self) -> ChartCommand {
        let raw_price = LinearAxis.price_at(self.y);
        if self.armed {
            ChartCommand::PlaceArmed {
                armed: self.ticket(),
                raw_price,
            }
        } else {
            ChartCommand::PlaceResting {
                side: self.side,
                kind: self.kind,
                raw_price,
            }
        }
    }
}

/// One pass: the button, the market and the axis it finds.
type Step<'a> = ([bool; 3], i64, &'a dyn PriceAxis);

/// Every command `steps` got out of `desk`, and whether a label showed after
/// the last one that held the button.
fn run(hand: Hand, desk: &mut Desk, steps: &[Step<'_>]) -> (Vec<ChartCommand>, bool) {
    let dir = ScratchDir::new("entry-press");
    let mut account = marked_account(&dir);
    let (mut sent, mut label) = (Vec::new(), false);
    for (id, (button, market, axis)) in (1..).zip(steps) {
        account.seed(&print(id, *market));
        let outcome = desk.handle_input(&account, &hand.frame(*button), Some(*axis));
        sent.extend(outcome.command);
        if button[1] {
            label = desk.gesture.cmd_preview.is_some();
        }
    }
    (sent, label)
}

fn refusal(sent: &[ChartCommand]) -> Option<ClickRefusal> {
    match sent {
        [ChartCommand::Refuse(refusal)] => Some(*refusal),
        _ => None,
    }
}

/// The market reaches or passes the price in the press's own frame, in between
/// or in the release's, for good or only for a moment: no order, one reason.
#[test]
fn a_market_that_reaches_the_price_sends_nothing_and_says_so() {
    let mut wrong = Wrong::default();
    for hand in hands() {
        for market in [hand.price, hand.past] {
            // (when, the market at the press, held, held again, let go)
            for (when, [press, hold, again, release]) in [
                ("in the press's frame", [market; 4]),
                ("in between", [100, market, market, market]),
                ("for a moment", [100, market, 100, 100]),
                ("in the release's frame", [100, 100, 100, market]),
            ] {
                let mut desk = hand.desk();
                let steps: [Step<'_>; 5] = [
                    (IDLE, 100, &LinearAxis),
                    (PRESS, press, &LinearAxis),
                    (HOLD, hold, &LinearAxis),
                    (HOLD, again, &LinearAxis),
                    (RELEASE, release, &LinearAxis),
                ];
                let (sent, label) = run(hand, &mut desk, &steps);
                let price = Decimal::from(hand.price);
                let want = match (press == 100, hand.armed, market == hand.price) {
                    (true, _, _) | (false, false, false) => ClickRefusal::Reached(price),
                    (false, false, true) => ClickRefusal::AtMarket(price),
                    (false, true, _) => ClickRefusal::CannotRest(match hand.kind {
                        EntryKind::Limit => {
                            quantick_trading::RejectReason::LimitOnWrongSide(hand.side)
                        }
                        _ => quantick_trading::RejectReason::StopOnWrongSide(hand.side),
                    }),
                };
                let row = format!("{hand:?}, market {market} {when}");
                wrong.check(&refusal(&sent), &Some(want), &format!("{row}: {sent:?}"));
                let shows = !hand.armed && release == market && hold == 100;
                wrong.check(&label, &shows, &format!("{row}: the label"));
            }
        }
    }
    wrong.none();
}

/// The whole click in one frame, the market gone past the label in that frame.
#[test]
fn a_click_in_one_frame_does_not_outrun_its_label() {
    let mut wrong = Wrong::default();
    for hand in hands() {
        for (market, orders) in [(100, 1), (hand.past, 0)] {
            let steps: [Step<'_>; 2] = [
                (IDLE, 100, &LinearAxis),
                ([true, false, true], market, &LinearAxis),
            ];
            let (sent, _) = run(hand, &mut hand.desk(), &steps);
            let row = format!("{hand:?}, market {market}: {sent:?}");
            let sends = usize::from(sent == [hand.order()]);
            wrong.check(&sends, &orders, &row);
            wrong.check(&refusal(&sent).is_some(), &(orders == 0), &row);
        }
    }
    wrong.none();
}

/// The market on the price from the start, whatever kind the aim is set to: the
/// click says so, a drag says nothing.
#[test]
fn a_click_on_the_markets_own_price_says_why_in_every_kind() {
    let mut wrong = Wrong::default();
    for kind in CmdEntryKind::ALL {
        for hand in hands().into_iter().filter(|hand| !hand.armed) {
            let mut desk = hand.desk();
            desk.cmd_trading.kind = kind;
            let at = hand.price;
            let steps: [Step<'_>; 3] = [
                (IDLE, at, &LinearAxis),
                (PRESS, at, &LinearAxis),
                (RELEASE, at, &LinearAxis),
            ];
            let (sent, _) = run(hand, &mut desk, &steps);
            let row = format!("{kind:?}, {hand:?}");
            let want = Some(ClickRefusal::AtMarket(Decimal::from(at)));
            wrong.check(&refusal(&sent), &want, &row);

            let dir = ScratchDir::new("entry-press-drag");
            let mut account = marked_account(&dir);
            account.seed(&print(1, at));
            let press = hand.frame(PRESS);
            let far = ChartFrame {
                pointer: Some(Point::new(400.0, hand.y + CLICK_TRAVEL_PX + 0.5)),
                ..hand.frame(RELEASE)
            };
            let drag = [press, far].map(|frame| {
                let outcome = desk.handle_input(&account, &frame, Some(&LinearAxis));
                outcome.command
            });
            wrong.check(&drag, &[None, None], &format!("{row}: a drag"));
        }
    }
    wrong.none();
}

/// Prices `low..high` over pixels `0..height`.
struct Axis {
    low: f64,
    high: f64,
    height: f64,
}

impl PriceAxis for Axis {
    fn y(&self, price: f64) -> f32 {
        ((self.high - price) / (self.high - self.low) * self.height) as f32
    }

    fn price_at(&self, y: f32) -> f64 {
        self.high - f64::from(y) / self.height * (self.high - self.low)
    }

    fn is_inverted(&self) -> bool {
        false
    }
}

/// The chart grows or shrinks, a call moves the range, a new range comes: the
/// label stays on the pressed price, on its new row, and that price is sent. A
/// range that leaves the price off the plot sends nothing.
#[test]
fn an_axis_that_changes_under_the_press_moves_the_label_not_the_price() {
    let axis = |low, high, height| Axis { low, high, height };
    let rows = [
        ("a lower chart", axis(80.0, 120.0, 250.0), true),
        ("a moved range", axis(85.0, 125.0, 400.0), true),
        ("a new range", axis(50.0, 200.0, 400.0), true),
        (
            "a range without the price",
            axis(200.0, 240.0, 400.0),
            false,
        ),
    ];
    let mut wrong = Wrong::default();
    for hand in hands() {
        for (what, moved, sends) in &rows {
            for held in [true, false] {
                let dir = ScratchDir::new("entry-press-axis");
                let account = marked_account(&dir);
                let mut desk = hand.desk();
                let row = format!("{hand:?}: {what}, held {held}");
                let mut step = |button, axis: &dyn PriceAxis| {
                    let command = desk.handle_input(&account, &hand.frame(button), Some(axis));
                    let label = (desk.gesture.cmd_preview).map(|aim| (aim.price, aim.pointer.y));
                    (command.command, label)
                };
                step(IDLE, &LinearAxis);
                step(PRESS, &LinearAxis);
                let price = Decimal::from(hand.price);
                let raw = LinearAxis.price_at(hand.y);
                let shown = (!hand.armed && *sends).then(|| (price, moved.y(raw)));
                if held {
                    wrong.check(&step(HOLD, moved), &(None, shown), &row);
                }
                let want = sends.then(|| hand.order());
                wrong.check(&step(RELEASE, moved), &(want, shown), &row);
            }
        }
    }
    wrong.none();
}

/// The size shown at the press is the size sent, or nothing is.
#[test]
fn a_size_that_changes_under_the_press_sends_nothing() {
    let mut wrong = Wrong::default();
    for hand in hands() {
        for (sizes, sends) in [(["3", "3"], true), (["4", "4"], false), (["4", "3"], false)] {
            let dir = ScratchDir::new("entry-press-size");
            let account = marked_account(&dir);
            let mut desk = hand.desk();
            desk.handle_input(&account, &hand.frame(PRESS), Some(&LinearAxis));
            let mut sent = Vec::new();
            for (button, size) in [HOLD, RELEASE].into_iter().zip(sizes) {
                desk.ticket.qty_text = size.to_owned();
                let outcome = desk.handle_input(&account, &hand.frame(button), Some(&LinearAxis));
                sent.extend(outcome.command);
            }
            let want = if sends {
                hand.order()
            } else {
                ChartCommand::Refuse(ClickRefusal::SizeChanged)
            };
            wrong.check(&sent, &vec![want], &format!("{hand:?}: {sizes:?}"));
        }
    }
    wrong.none();
}

/// The trading lock cuts a ticket of 3: the label shows the cut size and that is
/// the size that rests. A lock that moves under the press sends nothing.
#[test]
fn a_size_the_lock_cuts_is_the_size_shown_and_sent() {
    let limit = |contracts: i64| {
        let mut rules = LockRules::default();
        rules.max_size.enabled = true;
        rules.max_size.contracts = Decimal::from(contracts);
        rules
    };
    let mut wrong = Wrong::default();
    for hand in hands() {
        // (the lock's limit at the press, at the release, the size sent)
        for (before, after, size) in [(2, 2, Some(2)), (5, 5, Some(3)), (2, 1, None), (2, 5, None)]
        {
            let row = format!("{hand:?}: a limit of {before}, then {after}");
            let dir = ScratchDir::new("entry-press-lock");
            let mut account = marked_account(&dir);
            let lock = LockHandle::new(TradingLock::new(limit(before), None));
            lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
            account.set_trading_lock(lock.clone());
            let mut desk = hand.desk();
            for button in [IDLE, PRESS] {
                desk.handle_input(&account, &hand.frame(button), Some(&LinearAxis));
            }
            let shown = (desk.gesture.cmd_preview).map(|aim| aim.quantity);
            let cut = Some(Decimal::from(before.min(3)));
            wrong.check(&shown, &(!hand.armed).then_some(cut), &row);
            lock.set_rules(limit(after)).expect("rules a lock holds");
            let outcome = desk.handle_input(&account, &hand.frame(RELEASE), Some(&LinearAxis));
            let want = match size {
                Some(_) => hand.order(),
                None => ChartCommand::Refuse(ClickRefusal::SizeChanged),
            };
            wrong.check(&outcome.command, &Some(want), &row);
            if let Some(command) = outcome.command {
                let told = desk.carry_out(&mut account, command);
                wrong.check(&told.is_ok(), &size.is_some(), &row);
            }
            let resting: Vec<_> = (account.working_orders().iter())
                .map(|order| order.quantity)
                .collect();
            let want: Vec<_> = size.map(Decimal::from).into_iter().collect();
            wrong.check(&resting, &want, &row);
        }
    }
    wrong.none();
}

/// A hand that trembles, in the press's frame, later or in a click of a single
/// frame, sends the price under the button when it went down.
#[test]
fn a_hand_that_trembles_keeps_the_pressed_price() {
    let mut wrong = Wrong::default();
    let whole = [true, false, true];
    for hand in hands() {
        for travel in [-CLICK_TRAVEL_PX, CLICK_TRAVEL_PX] {
            for (what, buttons) in [
                ("frames", vec![PRESS, HOLD, RELEASE]),
                ("one", vec![IDLE, whole]),
            ] {
                let dir = ScratchDir::new("entry-press-tremble");
                let account = marked_account(&dir);
                let mut desk = hand.desk();
                let mut sent = Vec::new();
                for button in buttons {
                    let still = hand.frame(button);
                    let frame = ChartFrame {
                        pointer: if button == IDLE {
                            still.pointer
                        } else {
                            Some(Point::new(400.0, hand.y + travel))
                        },
                        click: ClickPass {
                            pressed_at: still.pointer.filter(|_| button[0]),
                            ..ClickPass::default()
                        },
                        ..still
                    };
                    let outcome = desk.handle_input(&account, &frame, Some(&LinearAxis));
                    sent.extend(outcome.command);
                }
                let row = format!("{hand:?}: {travel} in {what}");
                wrong.check(&sent, &vec![hand.order()], &row);
            }
        }
    }
    wrong.none();
}

/// The simulator and a broker answer alike: an order at or through the market
/// never leaves for the venue, and the refused click tells the trader why.
#[test]
fn no_route_gets_an_order_the_market_already_reached() {
    let mut wrong = Wrong::default();
    for broker in [false, true] {
        for hand in hands() {
            for market in [100, hand.price, hand.past] {
                let dir = ScratchDir::new("entry-press-route");
                let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
                let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
                if broker {
                    account.attach_broker(venue);
                }
                account.set_symbol("DESKX");
                account.seed(&print(0, market));
                account.take_toast();
                let mut desk = hand.desk();
                let price = f64::from(i32::try_from(hand.price).expect("a small price"));
                let placed = desk.place_resting(&mut account, hand.side, hand.kind, price);
                let rests = market == 100;
                let row = format!("{hand:?}, market {market}, broker {broker}");
                wrong.check(&placed, &Ok(rests), &row);
                wrong.check(&account.working_orders().len(), &usize::from(rests), &row);
                let submits = script.borrow().submits;
                wrong.check(&submits, &u32::from(rests && broker), &row);
                if !rests {
                    let toast = account.take_toast().unwrap_or_default();
                    let word = if broker { "DEMO: a " } else { "SIM: a " };
                    wrong.check(&toast.starts_with(word), &true, &format!("{row}: {toast}"));
                }

                let reached = ClickRefusal::Reached(Decimal::from(hand.price));
                let told = desk.carry_out(&mut account, ChartCommand::Refuse(reached));
                let told = told.map_err(|message| message.to_string());
                let word = if broker { "DEMO" } else { "SIM" };
                let want = format!(
                    "{word}: nothing sent - the market reached {} during the click",
                    hand.price
                );
                wrong.check(&told, &Err(want), &row);
            }
        }
    }
    wrong.none();
}
