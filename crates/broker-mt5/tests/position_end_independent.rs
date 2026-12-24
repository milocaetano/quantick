//! An independent try at making a position end larger, reversed or left open
//! without the trader being told: exits pressed while orders, answers and the
//! link misbehave.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/exchange.rs"]
mod exchange;

use exchange::{Answer, Exchange, MAGIC, SYMBOL};
use proptest::prelude::*;
use quantick_broker_mt5::fake::FakeBridge;
use quantick_broker_mt5::machine::{CLOSE_PENDING, EXIT_WAITS};
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::Side;
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, RejectReason, TradingVenue, VenueEvent, VenueNotice,
    VenueRequest,
};
use rust_decimal::Decimal;

const START: i64 = 1_800_000_000_000;

#[derive(Debug, Clone, Copy)]
enum Exit {
    Close,
    Flatten,
}

struct Desk {
    venue: Mt5Venue,
    exchange: Exchange,
    now: i64,
    said: Vec<VenueEvent>,
}

impl Desk {
    fn new(net: i64) -> Self {
        let (link, bridge) = FakeBridge::new();
        let config = BrokerConfig {
            symbol: SYMBOL.into(),
            magic: MAGIC,
            deviation_points: 10,
            session_tag: "s1".into(),
        };
        let venue = Mt5Venue::new(config, Box::new(link));
        bridge.connect("bridge-1");
        let mut desk = Self {
            venue,
            exchange: Exchange::new(bridge, net, "demo"),
            now: START,
            said: Vec::new(),
        };
        desk.poll();
        for _ in 0..3 {
            desk.pump(100);
        }
        assert!(desk.venue.core().write_block().is_none(), "ready to trade");
        assert_eq!(desk.shown(), net);
        desk
    }

    fn poll(&mut self) {
        self.exchange.now = self.now;
        let events = BrokerVenue::poll(&mut self.venue);
        self.said.extend(events);
        let events = BrokerVenue::tick(&mut self.venue, self.now);
        self.said.extend(events);
    }

    /// `ms` later the bridge answers what was sent and says its state.
    fn pump(&mut self, ms: i64) {
        self.now += ms;
        self.exchange.now = self.now;
        self.exchange.accept();
        self.exchange.state();
        self.poll();
    }

    /// Long enough for every order, late one and give-up to be over.
    fn settle(&mut self) {
        for _ in 0..24 {
            self.pump(900);
            self.exchange.fill_all();
        }
        self.pump(900);
    }

    /// With nothing on its way, a crossed close has no excuse any more.
    fn before_press(&mut self) {
        if self.venue.in_flight() == 0 && self.exchange.quiet() {
            self.exchange.excused = false;
        }
    }

    fn order(&mut self, signed: i64) {
        self.before_press();
        // A new order beside a close already sent can cross it: he asked.
        if self.venue.closes_in_flight() > 0 || self.exchange.queue.iter().any(|o| o.close) {
            self.exchange.excused = true;
        }
        let side = if signed > 0 { Side::Buy } else { Side::Sell };
        let intent = OrderIntent::market(side, Decimal::from(signed.abs()));
        let events = self.venue.submit(intent);
        self.said.extend(events);
    }

    fn limit(&mut self, signed: i64) {
        let side = if signed > 0 { Side::Buy } else { Side::Sell };
        let size = Decimal::from(signed.abs());
        let events = self
            .venue
            .submit(OrderIntent::limit(side, size, Decimal::from(10_000)));
        self.said.extend(events);
    }

    fn exit(&mut self, exit: Exit) {
        self.before_press();
        let events = match exit {
            Exit::Close => self.venue.close(CloseAmount::All),
            Exit::Flatten => self.venue.flatten(),
        };
        self.said.extend(events);
    }

    fn part(&mut self, quantity: i64) {
        self.before_press();
        let events = self
            .venue
            .close(CloseAmount::Partial(Decimal::from(quantity)));
        self.said.extend(events);
    }

    fn shown(&self) -> i64 {
        self.venue.position().map_or(0, |open| {
            let quantity: i64 = open.quantity.normalize().to_string().parse().unwrap();
            if open.side == Side::Buy {
                quantity
            } else {
                -quantity
            }
        })
    }

    fn log(&self) -> String {
        self.exchange.log.join(", ")
    }

    /// The account is flat, the venue agrees and nothing is left waiting.
    fn flat(&self) -> Result<(), String> {
        let (net, shown, idle) = (self.exchange.net, self.shown(), self.venue.is_idle());
        if (net, shown, idle) == (0, 0, true) && self.exchange.crossed.is_empty() {
            return Ok(());
        }
        Err(format!(
            "ends {net}, shown {shown}, idle {idle}, crossed {:?}\n  did: {}\n  said: {:?}",
            self.exchange.crossed,
            self.log(),
            self.said
        ))
    }

    fn said_unknown(&self) -> bool {
        (self.said.iter()).any(|event| {
            matches!(
                event,
                VenueEvent::Notice(VenueNotice::OutcomeUnknown { .. })
            )
        })
    }

    fn close_refused(&self) -> bool {
        (self.said.iter()).any(|event| {
            matches!(
                event,
                VenueEvent::Rejected(RejectReason::Venue {
                    request: Some(VenueRequest::Close),
                    ..
                })
            )
        })
    }

    fn close_unclear(&self) -> bool {
        (self.said.iter()).any(|event| {
            matches!(
                event,
                VenueEvent::Rejected(RejectReason::Unclear {
                    request: VenueRequest::Close,
                    ..
                })
            )
        })
    }

    /// The bridge's session breaks and comes back.
    fn drop_link(&mut self, executed: bool, filled: bool, same_process: bool) {
        self.exchange.mute = true;
        if executed {
            self.exchange.accept();
        }
        let _never_read = self.exchange.bridge.take_sent();
        self.exchange.bridge.disconnect();
        self.poll();
        if filled {
            self.exchange.fill_all();
        }
        self.now += 2_000;
        self.poll();
        self.exchange.new_session(same_process);
        let name = if same_process { "bridge-1" } else { "bridge-2" };
        self.exchange.bridge.connect(name);
        self.poll();
        self.pump(100);
    }

    /// The terminal holds the bridge for seven seconds inside one order.
    fn hang(&mut self, reached: usize) {
        self.exchange.accept_at_most(reached);
        for _ in 0..7 {
            self.now += 1_000;
            self.exchange.now = self.now;
            let events = BrokerVenue::tick(&mut self.venue, self.now);
            self.said.extend(events);
        }
        self.poll();
        self.pump(100);
    }
}

fn all_flat(cases: Vec<(String, Result<(), String>)>) {
    let wrong: Vec<String> = (cases.into_iter())
        .filter_map(|(case, end)| end.err().map(|why| format!("{case}: {why}")))
        .collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

// --- the answer that says nothing: known limit 1 -----------------------------

/// An order answered with a timeout, then the exit, then the order goes out.
#[test]
fn a_timed_out_order_that_goes_out_after_the_exit_ends_flat() {
    let mut cases = Vec::new();
    for (start, order) in [(1, -1), (1, -2), (1, 1), (3, -1), (0, 1)] {
        for exit in [Exit::Close, Exit::Flatten] {
            if start == 0 && matches!(exit, Exit::Close) {
                continue;
            }
            let mut desk = Desk::new(start);
            desk.exchange
                .answers
                .push_back(Answer::Timeout(Some(1_500)));
            desk.order(order);
            desk.pump(100);
            desk.exit(exit);
            desk.settle();
            cases.push((format!("{start}, {order}, {exit:?}"), desk.flat()));
        }
    }
    all_flat(cases);
}

/// A close answered with a timeout reads as refused, so it is pressed again.
#[test]
fn a_timed_out_close_pressed_again_ends_flat() {
    let mut cases = Vec::new();
    for exit in [Exit::Close, Exit::Flatten] {
        let mut desk = Desk::new(1);
        desk.exchange
            .answers
            .push_back(Answer::Timeout(Some(1_500)));
        desk.exit(exit);
        desk.pump(100);
        desk.exit(exit);
        desk.settle();
        cases.push((format!("{exit:?}"), desk.flat()));
    }
    all_flat(cases);
}

/// The last close of a waiting exit times out and is pressed again.
#[test]
fn a_timed_out_last_close_pressed_again_ends_flat() {
    let mut desk = Desk::new(0);
    desk.order(1);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    desk.exchange.fill_all();
    desk.exchange
        .answers
        .push_back(Answer::Timeout(Some(1_500)));
    desk.pump(100);
    desk.pump(100);
    assert!(desk.close_unclear(), "it is said: {:?}", desk.said);
    assert!(!desk.close_refused(), "nobody refused it: {:?}", desk.said);
    desk.exit(Exit::Flatten);
    desk.settle();
    all_flat(vec![("flatten again".to_owned(), desk.flat())]);
}

/// The part closed at once times out; the exit pressed again during the wait
/// must not send that part a second time.
#[test]
fn a_timed_out_first_part_is_not_sent_twice() {
    let mut desk = Desk::new(3);
    desk.order(-1);
    desk.pump(100);
    desk.exchange
        .answers
        .push_back(Answer::Timeout(Some(1_500)));
    desk.exit(Exit::Flatten);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    desk.exchange.accept();
    let closes = (desk.exchange.log.iter())
        .filter(|line| line.starts_with("close"))
        .count();
    let log = desk.log();
    desk.settle();
    assert_eq!(desk.flat(), Ok(()));
    assert_eq!(
        closes, 1,
        "sent again while the first may still go out: {log}"
    );
}

/// The answer comes during the wait: this is what the wait is for.
#[test]
fn a_timeout_during_the_wait_ends_flat_whether_the_order_goes_out_or_not() {
    let mut cases = Vec::new();
    for (start, order) in [(1, -1), (1, -2), (1, 1), (3, -1), (0, 1)] {
        for goes_out in [None, Some(1_500), Some(4_500)] {
            let mut desk = Desk::new(start);
            desk.exchange.answers.push_back(Answer::Timeout(goes_out));
            desk.order(order);
            desk.exit(Exit::Flatten);
            desk.settle();
            cases.push((format!("{start}, {order}, {goes_out:?}"), desk.flat()));
        }
    }
    all_flat(cases);
}

// --- fills in parts, stops, refusals -----------------------------------------

#[test]
fn parts_filled_between_presses_are_never_closed_twice() {
    let mut desk = Desk::new(5);
    desk.order(-3);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    desk.exchange.fill(0, 1);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    let close = (desk.exchange.queue.iter()).position(|order| order.close);
    desk.exchange.fill(close.unwrap(), 1);
    desk.pump(100);
    desk.exit(Exit::Close);
    // The exchange drops what is left of his order.
    let sell = (desk.exchange.queue.iter()).position(|order| !order.close);
    desk.exchange.drop_rest(sell.unwrap());
    desk.settle();
    assert_eq!(desk.flat(), Ok(()));
}

/// The stop takes the position while the exit waits.
#[test]
fn a_stop_filled_during_the_wait_ends_flat() {
    let mut cases = Vec::new();
    for (start, order) in [(2, -1), (1, -1), (1, -2), (1, 1)] {
        for close_reached in [false, true] {
            let mut desk = Desk::new(start);
            desk.order(order);
            desk.pump(100);
            desk.exit(Exit::Flatten);
            if close_reached {
                desk.exchange.accept();
            }
            desk.exchange.stop();
            desk.settle();
            let case = format!("{start}, {order}, close at the exchange {close_reached}");
            cases.push((case, desk.flat()));
        }
    }
    all_flat(cases);
}

/// The last close is refused, or dropped half filled: said, still shown, and
/// one more press finishes it.
#[test]
fn a_last_close_that_fails_is_said_and_can_be_pressed_again() {
    for refused in [true, false] {
        let mut desk = Desk::new(0);
        desk.order(3);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.exchange.fill_all();
        if refused {
            desk.exchange.answers.push_back(Answer::Refuse);
        }
        desk.said.clear();
        desk.pump(100);
        desk.pump(100);
        if !refused {
            desk.exchange.fill(0, 1);
            desk.exchange.drop_rest(0);
        }
        desk.pump(100);
        desk.pump(100);
        assert!(desk.close_refused(), "{refused}: {:?}", desk.said);
        assert_eq!(desk.shown(), if refused { 3 } else { 2 });
        assert!(!desk.venue.exit_waits());
        desk.exit(Exit::Flatten);
        desk.settle();
        assert_eq!(desk.flat(), Ok(()), "{refused}");
    }
}

/// His order is refused outright while the exit waits.
#[test]
fn a_refused_order_leaves_the_whole_position_to_the_exit() {
    let mut cases = Vec::new();
    for (start, order) in [(1, -1), (1, -2), (3, -1), (2, 1)] {
        let mut desk = Desk::new(start);
        desk.exchange.answers.push_back(Answer::Refuse);
        desk.order(order);
        desk.exit(Exit::Close);
        desk.settle();
        cases.push((format!("{start}, {order}"), desk.flat()));
    }
    all_flat(cases);
}

// --- limit orders ------------------------------------------------------------

/// A limit that fills as it arrives, then Flatten before its answer.
#[test]
fn an_unanswered_limit_filled_before_its_cancel_ends_flat() {
    let mut cases = Vec::new();
    for (start, limit) in [(0, 1), (1, 1), (1, -1), (2, -1)] {
        let mut desk = Desk::new(start);
        desk.limit(limit);
        desk.exit(Exit::Flatten);
        desk.exchange.accept_at_most(1);
        desk.exchange.fill_all();
        desk.settle();
        cases.push((format!("{start}, limit {limit}"), desk.flat()));
    }
    all_flat(cases);
}

/// A resting limit that fills just before its cancel arrives.
#[test]
fn a_resting_limit_filled_before_its_cancel_ends_flat() {
    let mut cases = Vec::new();
    for (start, limit) in [(0, 1), (1, 1), (1, -1), (2, -1)] {
        let mut desk = Desk::new(start);
        desk.limit(limit);
        desk.pump(100);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.exchange.fill_all();
        desk.settle();
        cases.push((format!("{start}, limit {limit}"), desk.flat()));
    }
    all_flat(cases);
}

// --- leaving during the wait --------------------------------------------------

/// Logged out with the order never answered, then with the link lost too.
#[test]
fn a_log_out_during_the_wait_ends_flat_and_calls_nothing_unknown() {
    for link_lost in [false, true] {
        let mut desk = Desk::new(1);
        desk.order(-2);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.exchange.logged_out = true;
        for _ in 0..12 {
            desk.pump(1_000);
        }
        if link_lost {
            desk.drop_link(true, false, true);
        }
        assert!(desk.venue.exit_waits(), "{link_lost}");
        assert!(!desk.said_unknown(), "{link_lost}: {:?}", desk.said);
        desk.exchange.logged_out = false;
        desk.pump(100);
        desk.settle();
        assert_eq!(desk.flat(), Ok(()), "{link_lost}");
        assert!(!desk.said_unknown(), "{link_lost}: {:?}", desk.said);
    }
}

/// Away to another asset and back while the order still rests: the exit was
/// given up aloud, and a new press works.
#[test]
fn an_asset_change_and_back_says_the_exit_is_gone_and_a_new_press_ends_flat() {
    for filled_while_away in [false, true] {
        let mut desk = Desk::new(1);
        desk.order(-2);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.said.clear();
        for symbol in ["WDOF27", SYMBOL] {
            let events = BrokerVenue::set_symbol(&mut desk.venue, symbol);
            desk.said.extend(events);
            desk.pump(100);
            if filled_while_away {
                desk.exchange.fill_all();
            }
        }
        let dropped = VenueEvent::Notice(VenueNotice::ExitDropped);
        assert!(desk.said.contains(&dropped), "{:?}", desk.said);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.settle();
        assert_eq!(desk.flat(), Ok(()), "{filled_while_away}");
    }
}

/// The kill switch takes the exit over; cleared before the bridge swept, the
/// exit is neither finished nor said to be gone.
#[test]
fn a_kill_switch_cleared_at_once_during_the_wait_does_not_lose_the_exit() {
    let mut desk = Desk::new(1);
    desk.order(1);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    let halted = desk.venue.halt();
    desk.said.extend(halted);
    let resumed = desk.venue.resume();
    desk.said.extend(resumed);
    desk.settle();
    assert!(!desk.venue.halted());
    let told = (desk.said).contains(&VenueEvent::Notice(VenueNotice::ExitDropped));
    assert!(desk.flat().is_ok() || told, "{:?}", desk.flat());
}

// --- anything, in any order --------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Step {
    Order(i64),
    Press(Exit),
    Part(i64),
    Pump,
    Refuse,
    Fill(usize, i64),
    DropRest(usize),
    Torn(usize, i64, bool),
    Wait,
    LogOut,
    LogIn,
    Link {
        executed: bool,
        filled: bool,
        same: bool,
    },
    Hang(usize),
    Stop,
    Timeout(Option<i64>),
}

fn press() -> impl Strategy<Value = Step> {
    prop_oneof![
        3 => prop::sample::select(vec![-3_i64, -2, -1, 1, 2, 3]).prop_map(Step::Order),
        2 => Just(Step::Press(Exit::Close)),
        2 => Just(Step::Press(Exit::Flatten)),
        1 => (1_i64..=3).prop_map(Step::Part),
    ]
}

fn market() -> impl Strategy<Value = Step> {
    prop_oneof![
        4 => Just(Step::Pump),
        1 => Just(Step::Refuse),
        3 => (0_usize..4, 1_i64..=3).prop_map(|(at, most)| Step::Fill(at, most)),
        1 => (0_usize..4).prop_map(Step::DropRest),
        2 => (0_usize..4, 1_i64..=3, any::<bool>())
            .prop_map(|(at, most, before)| Step::Torn(at, most, before)),
    ]
}

fn trouble() -> impl Strategy<Value = Step> {
    prop_oneof![
        1 => Just(Step::Wait),
        1 => Just(Step::LogOut),
        1 => Just(Step::LogIn),
        3 => any::<(bool, bool, bool)>()
            .prop_map(|(executed, filled, same)| Step::Link { executed, filled, same }),
        1 => (0_usize..3).prop_map(Step::Hang),
    ]
}

fn mischief() -> impl Strategy<Value = Step> {
    prop_oneof![
        1 => Just(Step::Stop),
        2 => prop::sample::select(vec![None, Some(500), Some(3_000)]).prop_map(Step::Timeout),
    ]
}

/// Take the steps, press Flatten last, and let everything end.
fn run(start: i64, steps: &[Step]) -> Result<(), String> {
    let mut desk = Desk::new(start);
    for step in steps {
        let queued = desk.exchange.queue.len();
        match *step {
            Step::Order(signed) => desk.order(signed),
            Step::Press(exit) => desk.exit(exit),
            Step::Part(quantity) => desk.part(quantity),
            Step::Pump => desk.pump(100),
            Step::Refuse => {
                desk.exchange.answers.push_back(Answer::Refuse);
                desk.pump(100);
                desk.exchange.answers.clear();
            }
            Step::Fill(at, most) if queued > 0 => desk.exchange.fill(at % queued, most),
            Step::DropRest(at) if queued > 0 => desk.exchange.drop_rest(at % queued),
            Step::Torn(at, most, before) if queued > 0 => {
                desk.now += 100;
                desk.exchange.torn_state(at % queued, most, before);
                desk.poll();
            }
            Step::Fill(..) | Step::DropRest(_) | Step::Torn(..) => {}
            Step::Wait => {
                for _ in 0..8 {
                    desk.pump(1_000);
                }
            }
            Step::LogOut => {
                desk.exchange.logged_out = true;
                desk.pump(100);
            }
            Step::LogIn => {
                desk.exchange.logged_out = false;
                desk.pump(100);
            }
            Step::Link {
                executed,
                filled,
                same,
            } => desk.drop_link(executed, filled, same),
            Step::Hang(reached) => desk.hang(reached),
            // A stop beside a plain close is the exchange's race, not an
            // exit's: the wait is what is tried here.
            Step::Stop if desk.venue.exit_waits() => desk.exchange.stop(),
            // Before the exit it is known limit 1.
            Step::Timeout(goes_out) if desk.venue.exit_waits() => {
                desk.exchange.answers.push_back(Answer::Timeout(goes_out));
                desk.pump(100);
                desk.exchange.answers.clear();
            }
            Step::Stop | Step::Timeout(_) => {}
        }
    }
    desk.exchange.logged_out = false;
    let pressed = (0..30).any(|_| {
        desk.said.clear();
        desk.exit(Exit::Flatten);
        let taken = desk.said.iter().all(|event| match event {
            VenueEvent::Rejected(RejectReason::Blocked(why)) => {
                *why == EXIT_WAITS || *why == CLOSE_PENDING
            }
            _ => true,
        });
        if !taken {
            desk.pump(500);
        }
        taken
    });
    if !pressed {
        return Err(format!("never taken: {:?}", desk.said));
    }
    desk.settle();
    desk.flat()
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 600,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config())]

    /// Presses, refusals, fills in parts, orders dropped, reads torn by a fill.
    #[test]
    fn whatever_the_market_does_the_last_flatten_ends_flat(
        start in -3_i64..=3,
        steps in prop::collection::vec(prop_oneof![press(), market()], 1..16),
    ) {
        let end = run(start, &steps);
        prop_assert!(end.is_ok(), "{}", end.unwrap_err());
    }

    /// And the link, the bridge and the terminal's login come and go.
    #[test]
    fn whatever_the_link_does_the_last_flatten_ends_flat(
        start in -3_i64..=3,
        steps in prop::collection::vec(prop_oneof![press(), market(), trouble()], 1..16),
    ) {
        let end = run(start, &steps);
        prop_assert!(end.is_ok(), "{}", end.unwrap_err());
    }

    /// And, while an exit waits, stops fill and answers time out.
    #[test]
    fn whatever_happens_during_the_wait_the_last_flatten_ends_flat(
        start in -3_i64..=3,
        steps in prop::collection::vec(prop_oneof![press(), market(), mischief()], 1..16),
    ) {
        let end = run(start, &steps);
        prop_assert!(end.is_ok(), "{}", end.unwrap_err());
    }
}
