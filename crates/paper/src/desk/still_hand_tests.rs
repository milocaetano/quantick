//! The price in the trader's hand under an axis that moves by itself: it
//! changes only when the hand does, and what the line said last is what is
//! sent. A 900 px pane over 1,380 points, as WING27 auto-fits.

use quantick_engine::Side;
use quantick_trading::{Bracket, BracketTarget, EntryKind, TradeMode};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::geometry::{Bounds, Point, PriceAxis, bracket_handle_rect};
use super::gesture::{ChartCommand, ChartFrame, ClickRefusal, PaperDrag};
use super::tests::{frame, print};
use super::{AimPaint, Desk, line_at};
use crate::PaperAccount;
use crate::account::Leg;
use crate::order_strategies::{OrderStrategy, StrategyRow};
use crate::scratch::ScratchDir;

const HEIGHT: f32 = 900.0;
const MARK: i64 = 187_700;

#[derive(Clone, Copy)]
struct Axis {
    low: f64,
    high: f64,
    inverted: bool,
}

impl PriceAxis for Axis {
    fn y(&self, price: f64) -> f32 {
        let frac = ((self.high - price) / (self.high - self.low)) as f32;
        HEIGHT * if self.inverted { 1.0 - frac } else { frac }
    }

    fn price_at(&self, y: f32) -> f64 {
        let frac = f64::from(y / HEIGHT);
        self.high - (self.high - self.low) * if self.inverted { 1.0 - frac } else { frac }
    }

    fn is_inverted(&self) -> bool {
        self.inverted
    }
}

impl Axis {
    const fn new(low: f64, high: f64) -> Self {
        Self {
            low,
            high,
            inverted: false,
        }
    }

    fn px(&self) -> f64 {
        (self.high - self.low) / f64::from(HEIGHT)
    }
}

/// The pane at the press, then what auto-fit does to it: a new high of 100
/// points, a slide, an old bar scrolling off, and a jump that leaves the line
/// outside.
const PRESSED: Axis = Axis::new(187_000.0, 188_380.0);
const MOVED: [Axis; 4] = [
    Axis::new(187_000.0, 188_480.0),
    Axis::new(187_150.0, 188_530.0),
    Axis::new(187_300.0, 188_100.0),
    Axis::new(188_000.0, 189_380.0),
];

fn on_pane(frame: ChartFrame) -> ChartFrame {
    let pane = Bounds::from_min_max(Point::new(0.0, 0.0), Point::new(800.0, HEIGHT));
    ChartFrame {
        chart: pane,
        aim_area: pane,
        ..frame
    }
}

fn pressed(at: Point) -> ChartFrame {
    on_pane(frame(at, false, true))
}

fn held(at: Point) -> ChartFrame {
    on_pane(super::tests::held(at, true, false))
}

fn released(at: Point) -> ChartFrame {
    on_pane(super::tests::held(at, false, true))
}

fn aimed(at: Point, click: bool) -> ChartFrame {
    on_pane(frame(at, true, click))
}

fn account(dir: &ScratchDir, broker: bool) -> PaperAccount {
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
    if broker {
        let (venue, _script) = crate::fake_broker::broker(TradeMode::Demo);
        account.attach_broker(venue);
    }
    account.set_symbol("WING27");
    account.seed(&print(0, MARK));
    account
}

/// One line the hand can take: the account it lives in, where to press and
/// which way to pull, and the level it rests at (`None` while it is only
/// being created).
struct Line {
    what: &'static str,
    account: PaperAccount,
    desk: Desk,
    press: Point,
    pull: f32,
    level: Option<i64>,
}

const KINDS: [&str; 8] = [
    "pending order",
    "position stop",
    "position target",
    "order's stop",
    "rung",
    "target pulled from the entry",
    "stop pulled from the entry",
    "stop pulled from its handle",
];

fn line(dir: &ScratchDir, broker: bool, what: &'static str) -> Line {
    let mut account = account(dir, broker);
    let mut desk = Desk::default();
    if matches!(what, "position stop" | "position target" | "order's stop") {
        desk.ticket.stop_offset_text = "200".to_owned();
        desk.ticket.profit_offset_text = "300".to_owned();
    }
    if what == "rung" {
        let rows = [(300, 100), (400, 200)].map(|(gain, loss)| StrategyRow {
            share_percent: Decimal::from(50),
            gain_ticks: Some(gain),
            loss_ticks: Some(loss),
            gain_points: None,
            loss_points: None,
        });
        let ladder = OrderStrategy {
            name: "halves".to_owned(),
            rows: rows.to_vec(),
        };
        account.set_order_strategies(vec![ladder], Some("halves"));
        desk.ticket.qty_text = "2".to_owned();
    }
    if matches!(what, "pending order" | "order's stop" | "rung") {
        let placed = desk.place_resting(&mut account, Side::Buy, EntryKind::Limit, 187_600.0);
        assert_eq!(placed, Ok(true), "{what}");
    } else {
        let mark = Decimal::from(MARK);
        let ticket = desk.ticket.parse_bracket(Side::Buy, mark).expect("offsets");
        let env = desk.account_env(&account, Side::Buy, mark);
        assert!(account.market(Side::Buy, mark, ticket, &env), "{what}");
        account.on_trade(&print(1, MARK));
    }
    let (level, pull) = match what {
        "pending order" => (Some(187_600), 40.0),
        "position stop" => (Some(187_500), 40.0),
        "position target" => (Some(188_000), -40.0),
        "order's stop" => (Some(187_400), 40.0),
        "rung" => (Some(187_500), 40.0),
        "target pulled from the entry" => (None, -40.0),
        _ => (None, 40.0),
    };
    let entry_y = PRESSED.y(MARK as f64);
    let press = if what == "stop pulled from its handle" {
        bracket_handle_rect(800.0, entry_y, false).center()
    } else {
        // Off the line's own row, as a hand lands.
        let row = level.map_or(entry_y, |level| PRESSED.y(level as f64));
        Point::new(400.0, row + 6.0)
    };
    Line {
        what,
        account,
        desk,
        press,
        pull,
        level,
    }
}

impl Line {
    fn drive(&mut self, frame: ChartFrame, axis: Axis) -> Option<ChartCommand> {
        let outcome = self.desk.handle_input(&self.account, &frame, Some(&axis));
        assert!(outcome.owned, "{}: the hand holds the line", self.what);
        outcome.command
    }

    /// What the held line says, and checks it paints on that same price.
    fn said(&self) -> Decimal {
        let line = match self.desk.gesture.drag {
            PaperDrag::CreateLeg { owner, leg } => PaperDrag::Leg { owner, leg },
            line => line,
        };
        let shown = self
            .desk
            .gesture
            .shown_level(line, self.level.map(Decimal::from), &self.account)
            .expect("a held line shows");
        assert!(shown.held, "{}", self.what);
        assert_eq!(
            Some(shown.price),
            shown.level.to_f64(),
            "{}: the line sits on the price it says",
            self.what
        );
        shown.level
    }

    fn raw(&self) -> f64 {
        self.desk.gesture.drag_price.expect("a line in the hand")
    }

    /// Press and pull in two frames on the axis the press saw.
    fn pull(&mut self) -> Point {
        let end = Point::new(self.press.x, self.press.y + self.pull);
        let half = Point::new(self.press.x, self.press.y + self.pull / 2.0);
        self.drive(pressed(self.press), PRESSED);
        self.drive(held(half), PRESSED);
        self.drive(held(end), PRESSED);
        end
    }
}

fn sent(command: Option<ChartCommand>) -> Option<Decimal> {
    match command? {
        ChartCommand::AmendOrder { price, .. } => Some(price),
        ChartCommand::AmendLeg { price, .. } | ChartCommand::AmendRung { price, .. } => price,
        other => panic!("no price in {other:?}"),
    }
}

/// Every line, on the simulator and on a broker: the hand stops, the axis
/// zooms, slides and jumps for many frames, and the release sends the price
/// first shown.
#[test]
fn a_still_hand_sends_the_price_it_was_shown() {
    for broker in [false, true] {
        for what in KINDS {
            let dir = ScratchDir::new("still-hand");
            let mut line = line(&dir, broker, what);
            let hand = line.pull();
            let (said, raw) = (line.said(), line.raw());
            for axis in MOVED.into_iter().cycle().take(60) {
                line.drive(held(hand), axis);
                assert_eq!(line.raw().to_bits(), raw.to_bits(), "{what}: held");
                assert_eq!(line.said(), said, "{what}: said");
            }
            let command = line.drive(released(hand), MOVED[0]);
            assert_eq!(sent(command), Some(said), "{what} (broker: {broker})");
            line.desk
                .carry_out(&mut line.account, command.expect("a price"))
                .expect("a drag has no offset to refuse");
            let account = &line.account;
            let rests = account.working_orders().iter().any(|order| {
                order.price == Some(said)
                    || order
                        .bracket
                        .parts()
                        .any(|part| part.stop_loss == Some(said))
            });
            let guards = account.venue().position().is_some_and(|position| {
                [position.stop_loss, position.take_profit].contains(&Some(said))
            });
            assert!(rests || guards, "{what}: the venue holds {said}");
        }
    }
}

/// What the chart shows changes while a stop is in the hand, and is back or
/// not when it is let go: what is asked for then, and what is said.
fn let_go_after(what: &str, back: bool) -> (Option<ChartCommand>, Option<String>) {
    let dir = ScratchDir::new("still-hand-login");
    let mut account = account(&dir, false);
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    account.seed(&print(0, MARK));
    let stop = Bracket::whole(Some(Decimal::from(187_500)), None);
    let mark = Decimal::from(MARK);
    let env = Desk::default().account_env(&account, Side::Buy, mark);
    assert!(account.market(Side::Buy, mark, stop, &env));
    account.on_trade(&print(1, MARK));
    if what == "simulator" {
        // Parked, it is shown only while something is open there.
        account.park_broker();
    }
    let mut line = Line {
        what: "position stop",
        account,
        desk: Desk::default(),
        press: Point::new(400.0, PRESSED.y(187_500.0) + 6.0),
        pull: 40.0,
        level: Some(187_500),
    };
    let show = |line: &mut Line, other: bool| {
        let mut script = script.borrow_mut();
        match what {
            "unread" => (script.logged_out, script.remembers) = (other, other),
            "simulator" => script.flat = other,
            "login" => script.login = Some(if other { 7 } else { 51_234_567 }),
            "server" => script.server = Some(if other { "OTHER-1" } else { "XPMT5-PRD" }),
            _ => {}
        }
        drop(script);
        let _ = line.account.poll_broker(1_000);
    };
    let end = Point::new(line.press.x, line.press.y + line.pull);
    let half = Point::new(line.press.x, line.press.y + line.pull / 2.0);
    line.drive(pressed(line.press), PRESSED);
    line.drive(held(half), PRESSED);
    show(&mut line, true);
    assert_eq!(line.drive(held(end), PRESSED), None);
    if back {
        show(&mut line, false);
    }
    let command = line.drive(released(end), PRESSED);
    let refused = matches!(command, Some(ChartCommand::Refuse(_)));
    let said = command.filter(|_| refused).map(|refusal| {
        let answer = line.desk.carry_out(&mut line.account, refusal);
        answer.expect_err("nothing is sent").to_string()
    });
    (command, said)
}

/// Only the release counts: the chart may show the simulator for a moment, or
/// the account may not read once, and the stop in the hand still goes.
#[test]
fn a_line_is_let_go_only_on_the_account_it_was_taken_on() {
    let (undisturbed, _) = let_go_after("nothing", true);
    assert!(sent(undisturbed).is_some());
    for what in ["unread", "simulator", "login", "server"] {
        let (command, _) = let_go_after(what, true);
        assert_eq!(command, undisturbed, "{what}, and back");
        let (command, said) = let_go_after(what, false);
        let refusal = ChartCommand::Refuse(ClickRefusal::OtherAccount);
        assert_eq!(command, Some(refusal), "{what}");
        let said = said.expect("said");
        assert!(said.contains("the line is where it was"), "{said}");
    }
}

/// After the axis moved under the hand, one pixel is one pixel's worth of
/// price, either way up, and never the distance the axis went.
#[test]
fn a_pixel_after_the_axis_moved_is_a_pixels_worth() {
    let inverted = Axis {
        inverted: true,
        ..MOVED[1]
    };
    for what in KINDS {
        for axis in [MOVED[0], MOVED[1], MOVED[2], inverted] {
            let dir = ScratchDir::new("still-hand-pixel");
            let mut line = line(&dir, false, what);
            let mut hand = line.pull();
            line.drive(held(hand), axis);
            for step in [1.0, 1.0, -1.0, -1.0, -1.0] {
                let before = line.raw();
                hand.y += step;
                line.drive(held(hand), axis);
                let moved = (line.raw() - before).abs();
                assert!(
                    moved > axis.px() * 0.9 && moved < axis.px() * 1.1,
                    "{what}: 1 px moved {moved} points, a pixel is {}",
                    axis.px()
                );
            }
            let said = line.said();
            assert_eq!(sent(line.drive(released(hand), axis)), Some(said), "{what}");
        }
    }
}

/// The first step past the click threshold starts from the line, too: a slow
/// pull never jumps.
#[test]
fn a_slow_pull_leaves_the_line_without_a_jump() {
    for what in &KINDS[..5] {
        let dir = ScratchDir::new("still-hand-slow");
        let mut line = line(&dir, false, what);
        let mut hand = line.press;
        line.drive(pressed(hand), PRESSED);
        let mut before = line.level.expect("a resting line") as f64;
        for _ in 0..12 {
            hand.y += 1.0;
            line.drive(held(hand), PRESSED);
            let moved = (line.raw() - before).abs();
            assert!(moved < PRESSED.px() * 1.1, "{what}: {moved} points");
            before = line.raw();
        }
        assert!(before < line.level.expect("resting") as f64, "{what}");
    }
}

/// A click amends nothing, wherever in the grab band it lands, however the
/// axis moves under it and with a hand that trembles; nor does a line pulled
/// and set back on its own level.
#[test]
fn a_click_on_a_line_never_moves_it() {
    for what in &KINDS[..7] {
        for tremble in [0.0, 3.0] {
            let dir = ScratchDir::new("still-hand-click");
            let mut line = line(&dir, false, what);
            let mut hand = line.press;
            line.drive(pressed(hand), PRESSED);
            hand.y += tremble;
            for axis in MOVED {
                line.drive(held(hand), axis);
                if let Some(level) = line.level {
                    assert_eq!(line.said(), Decimal::from(level), "{what}");
                }
            }
            let expected = (*what != "pending order").then_some(ChartCommand::FlipPnl);
            assert_eq!(line.drive(released(hand), MOVED[0]), expected, "{what}");
        }
    }

    let dir = ScratchDir::new("still-hand-back");
    let mut line = line(&dir, false, "pending order");
    let hand = line.press;
    line.pull();
    // The 4 px that told the pull from a click are not the line's.
    let home = Point::new(hand.x, hand.y + 4.0);
    assert_eq!(line.drive(released(home), PRESSED), None, "set back");
}

/// The line stops at the pane's edge with the pointer past it, and follows
/// again once the pointer is back within a grab's reach (14 px) of it.
#[test]
fn a_pull_past_the_pane_stops_at_its_edge() {
    let dir = ScratchDir::new("still-hand-edge");
    let mut line = line(&dir, false, "pending order");
    let mut hand = line.pull();
    hand.y = HEIGHT + 500.0;
    line.drive(held(hand), PRESSED);
    let edge = line.raw();
    assert_eq!(line.said(), Decimal::from(187_001), "the last tick inside");
    hand.y = HEIGHT + 100.0;
    line.drive(held(hand), PRESSED);
    assert_eq!(line.raw().to_bits(), edge.to_bits(), "still past the edge");
    hand.y = HEIGHT - 100.0;
    line.drive(held(hand), PRESSED);
    assert!((line.raw() - edge - 114.0 * PRESSED.px()).abs() < 1e-3);
}

/// The held key's aim obeys the same rule: the click rests what the preview
/// said, the preview rides its price's row, and an aim the axis took off the
/// pane places nothing.
#[test]
fn a_still_aim_rests_the_price_it_showed() {
    let dir = ScratchDir::new("still-hand-aim");
    let mut account = account(&dir, false);
    let mut desk = Desk::default();
    let mut hand = Point::new(400.0, 600.0);
    let aim = |desk: &mut Desk, account: &PaperAccount, hand, axis: Axis, click| {
        let outcome = desk.handle_input(account, &aimed(hand, click), Some(&axis));
        (desk.gesture.cmd_preview, outcome.command)
    };
    let first = aim(&mut desk, &account, hand, PRESSED, false)
        .0
        .expect("up");
    assert_eq!(first.price, account.snap(PRESSED.price_at(600.0)));
    for axis in MOVED.into_iter().cycle().take(40) {
        let said = aim(&mut desk, &account, hand, axis, false).0;
        if axis.low > 188_000.0 - 1.0 {
            assert_eq!(said, None, "its price left the pane");
            continue;
        }
        let said = said.expect("the aim is still up");
        assert_eq!(said.raw_price.to_bits(), first.raw_price.to_bits());
        assert_eq!(said.price, first.price);
        assert_eq!(said.pointer.y, axis.y(said.raw_price));
        let pane = aimed(hand, false).aim_area;
        let Some(AimPaint::Full(painted)) = desk.aim_paint(pane, true, &axis) else {
            panic!("the aim paints");
        };
        let row = axis.y(said.price.to_f64().expect("a price"));
        assert_eq!(painted.pointer.y, row, "the line sits on the price it says");
    }
    let gone = aim(&mut desk, &account, hand, MOVED[3], true);
    assert_eq!(gone, (None, None), "a click places no unseen price");

    hand.y += 1.0;
    aim(&mut desk, &account, hand, MOVED[0], false);
    let (nudged, command) = aim(&mut desk, &account, hand, MOVED[0], true);
    let nudged = nudged.expect("the aim is up");
    assert!((nudged.raw_price - first.raw_price).abs() < MOVED[0].px() * 1.1);
    desk.carry_out(&mut account, command.expect("the click places"))
        .expect("no offsets");
    assert_eq!(account.working_orders()[0].price, Some(nudged.price));

    // The second press of a double click, the new line away from the pointer.
    assert_eq!(line_at(&account, hand, &MOVED[0]), None);
    assert_eq!(aim(&mut desk, &account, hand, MOVED[0], true), (None, None));

    // Letting the key go puts the next aim back under the pointer.
    desk.handle_input(&account, &held(hand), Some(&MOVED[0]));
    let fresh = aim(&mut desk, &account, hand, MOVED[0], false).0;
    let fresh = fresh.expect("a new aim");
    assert_eq!(fresh.price, account.snap(MOVED[0].price_at(hand.y)));
}

/// An order handle's leg belongs to the order, on the same rule.
#[test]
fn an_orders_handle_holds_its_price_too() {
    let dir = ScratchDir::new("still-hand-order-handle");
    let mut line = line(&dir, true, "pending order");
    let entry_y = PRESSED.y(187_600.0);
    line.press = bracket_handle_rect(800.0, entry_y, false).center();
    line.level = None;
    let hand = line.pull();
    let owner = BracketTarget::Order(line.account.working_orders()[0].id);
    let leg = Leg::StopLoss;
    assert_eq!(line.desk.gesture.drag, PaperDrag::CreateLeg { owner, leg });
    let said = line.said();
    line.drive(held(hand), MOVED[2]);
    assert_eq!(sent(line.drive(released(hand), MOVED[0])), Some(said));
}

/// A floating chart over a docked one: the docked pass answers first in every
/// frame, on chrome or with no pointer, and neither lends the float its axis
/// nor lets its aim move under a still hand.
#[test]
fn another_panes_pass_leaves_the_aim_alone() {
    let dir = ScratchDir::new("still-hand-panes");
    let account = account(&dir, false);
    let hand = Point::new(400.0, 600.0);
    let docked = |pointer, on_chrome| ChartFrame {
        pointer,
        on_chrome,
        ..aimed(hand, false)
    };
    let float = ChartFrame {
        pane: 7,
        ..aimed(hand, false)
    };
    for pass in [
        docked(Some(hand), true),
        docked(None, false),
        // Another OS window's pass sees no key.
        on_pane(frame(hand, false, false)),
    ] {
        let mut desk = Desk::default();
        for axis in [MOVED[2], MOVED[1], MOVED[0]] {
            desk.handle_input(&account, &pass, Some(&PRESSED));
            assert_eq!(
                desk.gesture.cmd_preview, None,
                "the docked pane aims nothing"
            );
            desk.handle_input(&account, &float, Some(&axis));
            let preview = desk.gesture.cmd_preview.expect("the float aims");
            let under_the_hand = MOVED[2].price_at(hand.y);
            assert_eq!(preview.raw_price.to_bits(), under_the_hand.to_bits());
        }
    }
}

/// A frame with no pointer or no axis leaves the price as it was, and a
/// release there sends it; an order filled in the hand is not amended.
#[test]
fn a_blind_frame_keeps_the_price() {
    let dir = ScratchDir::new("still-hand-blind");
    let mut line = line(&dir, false, "pending order");
    let hand = line.pull();
    let said = line.said();
    let blind = |frame| ChartFrame {
        pointer: None,
        ..frame
    };
    line.drive(blind(held(hand)), MOVED[1]);
    let no_axis = line.desk.handle_input(&line.account, &held(hand), None);
    assert!(no_axis.owned);
    assert_eq!(line.said(), said);
    line.account.on_trade(&print(1, 187_590));
    assert!(line.account.working_orders().is_empty(), "it filled");
    let command = line.drive(blind(released(hand)), MOVED[1]);
    assert_eq!(sent(command), Some(said));
    line.desk
        .carry_out(&mut line.account, command.expect("a price"))
        .expect("the venue answers");
    assert!(line.account.working_orders().is_empty(), "nothing to amend");
}

/// On a tick many pixels tall the line stops at the last tick inside the
/// pane, still painted, and an entry off the tick births its leg on the side
/// it was pulled to.
#[test]
fn a_coarse_tick_keeps_the_line_painted_and_the_leg_on_its_side() {
    let coarse = Axis::new(187_598.4, 187_601.3);
    let dir = ScratchDir::new("still-hand-coarse");
    let mut order = line(&dir, false, "pending order");
    order.press = Point::new(400.0, coarse.y(187_600.0));
    order.drive(pressed(order.press), coarse);
    order.drive(held(Point::new(400.0, 2_000.0)), coarse);
    assert_eq!(order.said(), Decimal::from(187_599));

    // Averages of 187,700.5 and 187,701.5: one snaps down, one up.
    for (second, pull, born) in [
        (MARK + 1, -1.0, Leg::TakeProfit),
        (MARK + 1, 1.0, Leg::StopLoss),
        (MARK + 3, -1.0, Leg::TakeProfit),
        (MARK + 3, 1.0, Leg::StopLoss),
    ] {
        let dir = ScratchDir::new("still-hand-off-tick");
        let mut entry = line(&dir, false, "target pulled from the entry");
        let mark = Decimal::from(second);
        let env = entry.desk.account_env(&entry.account, Side::Buy, mark);
        let bare = quantick_trading::Bracket::whole(None, None);
        entry.account.on_trade(&print(2, second));
        assert!(entry.account.market(Side::Buy, mark, bare, &env));
        entry.account.on_trade(&print(3, second));
        let average = entry.account.venue().position().expect("long").avg_price;
        assert!(!average.fract().is_zero(), "{average} is off the tick");
        entry.press.y = PRESSED.y(average.to_f64().expect("a price")).round();
        entry.drive(pressed(entry.press), PRESSED);
        for step in 1_u8..=8 {
            let hand = Point::new(400.0, entry.press.y + pull * f32::from(step));
            entry.drive(held(hand), PRESSED);
            if let PaperDrag::CreateLeg { leg, .. } = entry.desk.gesture.drag {
                assert_eq!(leg, born, "{average} pulled {pull} at step {step}");
                assert_eq!(entry.said() > average, born == Leg::TakeProfit);
            }
        }
        assert!(matches!(
            entry.desk.gesture.drag,
            PaperDrag::CreateLeg { .. }
        ));
    }
}

/// A pan takes the axis along with the hand: the aim over that pane starts
/// again under the pointer. Travel without one, or another pane's, leaves it
/// alone.
#[test]
fn a_pan_puts_the_aim_back_under_the_pointer() {
    for (pane, panned, fresh) in [(0, true, true), (0, false, false), (7, true, false)] {
        let dir = ScratchDir::new("still-hand-pan");
        let account = account(&dir, false);
        let mut desk = Desk::default();
        let (from, to) = (Point::new(400.0, 600.0), Point::new(400.0, 500.0));
        desk.handle_input(&account, &aimed(from, false), Some(&PRESSED));
        desk.follow_pan(pane, panned);
        desk.handle_input(&account, &aimed(to, false), Some(&MOVED[1]));
        let aim = desk.gesture.cmd_preview.expect("the aim is up");
        let under = aim.price == account.snap(MOVED[1].price_at(to.y));
        assert_eq!(under, fresh, "pane {pane}, panned {panned}");
    }
}
