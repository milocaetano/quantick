//! Reverse, the trading lock's flatten and the way back to Simulated, over
//! the real MetaTrader venue with an order still on its way. Here because
//! only this crate may link both the venue and the paper account.

#[path = "../../../../broker-mt5/tests/independent/doubt.rs"]
mod doubt;
#[path = "../../../../broker-mt5/tests/independent/exits.rs"]
mod exits;
#[path = "../../../../broker-mt5/tests/independent/half_read.rs"]
mod half_read;
#[path = "../../../../broker-mt5/tests/independent/random.rs"]
mod random;

use proptest::prelude::*;
use quantick_broker_mt5::fake::FakeBridge;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::route::{
    AccountsPort, Actor, BrokerDesk, HOLD_TO_ARM_MS, Leave, Route, RouteRequest, SourceFacts,
};
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
use quantick_trading::{Bracket, OrderIntent};
use rust_decimal::Decimal;

use super::day_across_charts_independent_tests::{desk, exchange};
use crate::scratch::ScratchDir;
use exchange::{Answer, Comments, Exchange, MAGIC, SYMBOL};

const OPENED: i64 = 125_000;
/// Two contracts 550 points down: past the limit of 1000 and the 100 over it.
const PAST_THE_LIMIT: i64 = 124_450;
const LIVE: SourceFacts = SourceFacts {
    broker_enabled: true,
    source_routes: true,
    replay: false,
};

struct OneTab<'a>(&'a mut PaperAccount);

impl AccountsPort for OneTab<'_> {
    fn active_tab(&self) -> u64 {
        1
    }
    fn account(&self, key: u64) -> Option<&PaperAccount> {
        (key == 1).then_some(&*self.0)
    }
    fn account_mut(&mut self, key: u64) -> Option<&mut PaperAccount> {
        (key == 1).then_some(&mut *self.0)
    }
    fn tabs(&self) -> Vec<u64> {
        vec![1]
    }
}

struct Chart {
    account: PaperAccount,
    desk: BrokerDesk,
    exchange: Exchange,
    now_ms: i64,
    prints: u64,
    dir: ScratchDir,
}

impl Chart {
    fn long_on_real(net: i64, daily_limit: bool) -> Self {
        let mut chart = Self::before_the_first_print(net, daily_limit);
        chart.print(OPENED);
        assert_eq!(chart.account.route_kind(), Route::Real);
        assert_eq!(chart.shown(), net);
        chart
    }

    /// REAL armed with no price yet: the market is closed.
    fn before_the_first_print(net: i64, daily_limit: bool) -> Self {
        let dir = ScratchDir::new("position-end-independent");
        let mut rules = LockRules::default();
        rules.daily_loss.enabled = daily_limit;
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
        let _ = account.set_symbol(SYMBOL);
        account.set_trading_lock(lock);

        let (link, bridge) = FakeBridge::new();
        let config = BrokerConfig {
            symbol: SYMBOL.to_owned(),
            magic: MAGIC,
            deviation_points: 10,
            session_tag: "t".to_owned(),
        };
        let mut desk = BrokerDesk::new();
        desk.install(Box::new(Mt5Venue::new(config, Box::new(link))));
        bridge.connect("bridge-1");
        let mut exchange = Exchange::new(bridge, net, "real");
        exchange.price = OPENED;
        exchange.average = Decimal::from(OPENED);
        let mut chart = Self {
            account,
            desk,
            exchange,
            now_ms: 0,
            prints: 0,
            dir,
        };
        chart.frame();
        chart.pump();
        chart.pump();
        let mut port = OneTab(&mut chart.account);
        (chart.desk.hold_start(&port, LIVE, chart.now_ms)).expect("REAL is available");
        chart.now_ms += HOLD_TO_ARM_MS;
        (chart.desk).hold_still(&mut port, LIVE, chart.now_ms);
        chart.pump();
        assert_eq!(chart.account.route_kind(), Route::Real);
        chart
    }

    fn frame(&mut self) {
        self.now_ms += 500;
        self.exchange.now = self.now_ms;
        self.account.tell_broker_time(self.now_ms);
        (self.desk).frame(&mut OneTab(&mut self.account), LIVE, self.now_ms);
    }

    /// The bridge answers what was sent and says its state; a frame reads it.
    fn pump(&mut self) {
        self.exchange.accept();
        self.exchange.state();
        self.frame();
    }

    /// A fill in the middle of one read.
    fn torn(&mut self, at: usize, most: i64, orders_from_before: bool) {
        (self.exchange).torn_state(at, most, orders_from_before);
        self.frame();
    }

    /// The bridge's session breaks and comes back.
    fn drop_link(&mut self, executed: bool, same_process: bool) {
        self.exchange.mute = true;
        if executed {
            self.exchange.accept();
        }
        let _never_read = self.exchange.bridge.take_sent();
        self.exchange.bridge.disconnect();
        self.frame();
        let name = self.exchange.new_session(same_process);
        self.exchange.bridge.connect(&name);
        self.frame();
        self.pump();
    }

    fn settle(&mut self) {
        for _ in 0..24 {
            self.pump();
            self.exchange.fill_all();
        }
        self.pump();
    }

    fn print(&mut self, price: i64) {
        self.prints += 1;
        self.account.on_trade(&Trade {
            agg_id: self.prints,
            timestamp_ms: self.now_ms,
            price: Decimal::from(price),
            quantity: Decimal::ONE,
            side: Side::Buy,
        });
    }

    fn sell(&mut self, intent: OrderIntent) {
        let sent = self.account.try_place_intent(intent);
        assert!(sent.is_ok(), "{sent:?}");
    }

    fn sell_market(&mut self) {
        self.sell(OrderIntent::market(Side::Sell, Decimal::ONE));
    }

    fn leave(&mut self, leave: Leave) {
        let request = RouteRequest::new(Route::Sim, Actor::Trader, Some(leave));
        let left = (self.desk).request(&mut OneTab(&mut self.account), LIVE, request);
        assert_eq!(left, Ok(()));
    }

    fn shown(&self) -> i64 {
        self.account.position_summary().map_or(0, |open| {
            let quantity: i64 = open
                .quantity
                .normalize()
                .to_string()
                .parse()
                .expect("whole");
            if open.side == Side::Buy {
                quantity
            } else {
                -quantity
            }
        })
    }

    fn end(&self) -> (i64, i64) {
        (self.exchange.net, self.shown())
    }
}

#[test]
fn two_reverses_at_the_broker_turn_once() {
    let mut chart = Chart::long_on_real(1, false);
    let _ = chart.account.try_reverse_position(Bracket::none());
    assert!(chart.account.try_reverse_position(Bracket::none()).is_err());
    chart.pump();
    assert!(chart.account.try_reverse_position(Bracket::none()).is_err());
    chart.settle();
    assert_eq!(chart.end(), (-1, -1), "{:?}", chart.exchange.log);
}

/// The first Reverse is answered with a timeout and goes out after the second.
#[test]
fn a_reverse_after_a_timed_out_one_does_not_open_a_larger_position() {
    let mut chart = Chart::long_on_real(1, false);
    let late = Answer::Timeout(Some(1_500));
    chart.exchange.answers.push_back(late);
    let _ = chart.account.try_reverse_position(Bracket::none());
    chart.pump();
    let _ = chart.account.try_reverse_position(Bracket::none());
    chart.settle();
    assert_eq!(chart.end(), (-1, -1), "{:?}", chart.exchange.log);
}

/// A sell limit not answered yet may take the position off before the
/// Reverse sized on it arrives.
#[test]
fn a_reverse_beside_an_unanswered_limit_does_not_open_a_larger_position() {
    let mut chart = Chart::long_on_real(1, false);
    let price = Decimal::from(OPENED + 5);
    chart.sell(OrderIntent::limit(Side::Sell, Decimal::ONE, price));
    assert!(chart.account.try_reverse_position(Bracket::none()).is_err());
    chart.settle();
    // Refused, so only the limit filled.
    assert_eq!(chart.end(), (0, 0), "{:?}", chart.exchange.log);
}

/// The lock fires while his sell is on its way, with and without his own
/// Flatten before or after it.
#[test]
fn the_locks_flatten_beside_an_order_on_its_way_ends_flat() {
    for (before, after) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("his flatten before {before}, after {after}");
        let mut chart = Chart::long_on_real(2, true);
        chart.sell_market();
        if before {
            let _ = chart.account.flatten();
        }
        chart.print(PAST_THE_LIMIT);
        chart.frame();
        if after {
            let _ = chart.account.flatten();
        }
        chart.settle();
        let log = chart.exchange.log.join(", ");
        assert_eq!(chart.end(), (0, 0), "{case}: {log}");
        assert_eq!(
            chart.exchange.crossed,
            Vec::<String>::new(),
            "{case}: {log}"
        );
        assert_eq!(log.matches("close -").count(), 1, "{case}: {log}");
        let notice = chart.account.take_lock_close();
        assert!(
            notice.iter().all(|said| said.title.contains("is closed")),
            "{case}: {notice:?}"
        );
    }
}

/// Back to Simulated during the wait, either way: the broker's exit still
/// ends, and nothing of it reaches the simulator.
#[test]
fn back_to_simulated_during_the_wait_ends_flat_at_the_broker() {
    for leave in [Leave::FlattenFirst, Leave::LeaveAtBroker] {
        let mut chart = Chart::long_on_real(3, false);
        chart.sell_market();
        chart.pump();
        if leave == Leave::LeaveAtBroker {
            let _ = chart.account.flatten();
        }
        chart.leave(leave);
        assert_eq!(chart.desk.route().route(), Route::Sim);
        assert_eq!(chart.account.route_kind(), Route::Real, "still in view");
        chart.settle();
        let log = &chart.exchange.log;
        assert_eq!(chart.end(), (0, 0), "{leave:?}: {log:?}");
        assert_eq!(chart.exchange.crossed, Vec::<String>::new(), "{leave:?}");
        assert_eq!(chart.account.route_kind(), Route::Sim, "{leave:?}");
        assert!(chart.account.is_flat(), "{leave:?}");
    }
}

/// What the trader had sent, and what was answered without saying whether it
/// went out, before he goes back to Simulated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Sell,
    Buy,
    Close,
    Flatten,
    Reverse,
}

fn leave_after(net: i64, sent: Sent, answer: Answer, leave: Leave, pumps: usize) -> Chart {
    let mut chart = Chart::long_on_real(net, false);
    chart.exchange.answers.push_back(answer);
    match sent {
        Sent::Sell => chart.sell_market(),
        Sent::Buy => chart.sell(OrderIntent::market(Side::Buy, Decimal::ONE)),
        Sent::Close => {
            let _ = chart.account.close_position();
        }
        Sent::Flatten => {
            let _ = chart.account.flatten();
        }
        Sent::Reverse => {
            let _ = chart.account.try_reverse_position(Bracket::none());
        }
    }
    for _ in 0..pumps {
        chart.pump();
    }
    chart.leave(leave);
    chart
}

/// Back to Simulated after an answer that said nothing, the order or close
/// going out late or never. Flattened first it ends flat; left at the broker,
/// what is open stays in view.
#[test]
fn leaving_for_simulated_after_a_timeout_leaves_nothing_unseen() {
    let mut wrong = Vec::new();
    for goes_out in [None, Some(1_500), Some(4_000), Some(5_400)] {
        for answer in [
            Answer::Timeout(goes_out),
            Answer::ServerLost(goes_out),
            Answer::Nothing(goes_out),
        ] {
            for (net, sent) in [
                (1, Sent::Sell),
                (3, Sent::Sell),
                (1, Sent::Buy),
                (0, Sent::Buy),
                (0, Sent::Sell),
                (1, Sent::Close),
                (2, Sent::Flatten),
                (1, Sent::Reverse),
            ] {
                for leave in [Leave::FlattenFirst, Leave::LeaveAtBroker] {
                    for pumps in [0, 1, 4] {
                        let mut chart = leave_after(net, sent, answer, leave, pumps);
                        chart.settle();
                        let end = chart.end();
                        let kind = chart.account.route_kind();
                        let sim = chart.desk.route().route() == Route::Sim;
                        let seen = end.0 == end.1 && (end.0 == 0 || kind == Route::Real);
                        let flat = leave == Leave::LeaveAtBroker || end == (0, 0);
                        if !(seen && flat && sim && chart.exchange.crossed.is_empty()) {
                            wrong.push(format!(
                                "{net}, {sent:?}, {answer:?}, {leave:?}, {pumps} pumps: \
                                 ends {end:?} on {kind:?}, sim {sim}, crossed {:?}, {}",
                                chart.exchange.crossed,
                                chart.exchange.log.join(", ")
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Known limit 1, only looked at: ten seconds late, after the way back.
#[test]
fn an_order_later_than_the_wait_is_only_looked_at() {
    for leave in [Leave::FlattenFirst, Leave::LeaveAtBroker] {
        let late = Answer::Timeout(Some(10_000));
        let mut chart = leave_after(1, Sent::Sell, late, leave, 1);
        chart.settle();
        let kind = chart.account.route_kind();
        random::log(&format!(
            "LOOKED AT {leave:?}: (broker, shown) {:?} on {kind:?}, toast {:?}, {}",
            chart.end(),
            chart.desk.take_toast(),
            chart.exchange.log.join(", ")
        ));
    }
}

/// The first Reverse filled in the middle of a read: the position shown is
/// from before it, and a second Reverse is sized on it.
#[test]
fn a_reverse_on_a_torn_read_does_not_open_a_larger_position() {
    let mut wrong = Vec::new();
    for net in [1, 2, 3] {
        for orders_from_before in [false, true] {
            let mut chart = Chart::long_on_real(net, false);
            let _ = chart.account.try_reverse_position(Bracket::none());
            chart.pump();
            chart.torn(0, 99, orders_from_before);
            let _ = chart.account.try_reverse_position(Bracket::none());
            chart.settle();
            if chart.end().0.abs() > net || chart.end().0 != chart.end().1 {
                wrong.push(format!(
                    "{net}: {:?}, {:?}",
                    chart.end(),
                    chart.exchange.log
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[derive(Debug, Clone, Copy)]
enum Turn {
    Reverse,
    Pump,
    Fill(i64),
    Torn(i64, bool),
    Drop,
    Arm(Answer),
    Link { executed: bool, same: bool },
}

fn turn(torn: bool) -> impl Strategy<Value = Turn> {
    let late = prop::sample::select(vec![None, Some(400), Some(3_000), Some(5_000)]);
    prop_oneof![
        6 => Just(Turn::Reverse),
        5 => Just(Turn::Pump),
        3 => (1_i64..=6).prop_map(Turn::Fill),
        2 => (1_i64..=6, any::<bool>()).prop_map(move |(most, before)| {
            if torn { Turn::Torn(most, before) } else { Turn::Fill(most) }
        }),
        1 => Just(Turn::Drop),
        1 => Just(Turn::Arm(Answer::Refuse)),
        1 => Just(Turn::Arm(Answer::NoTicket)),
        1 => late.clone().prop_map(|at| Turn::Arm(Answer::Timeout(at))),
        1 => late.prop_map(|at| Turn::Arm(Answer::Nothing(at))),
        2 => any::<(bool, bool)>().prop_map(|(executed, same)| Turn::Link { executed, same }),
    ]
}

/// Only Reverse is pressed: the position never gets larger than the first.
fn turned(net: i64, turns: &[Turn]) -> Result<(), String> {
    let mut chart = Chart::long_on_real(net, false);
    for turn in turns {
        let queued = !chart.exchange.queue.is_empty();
        match *turn {
            Turn::Reverse if chart.account.route_kind() == Route::Real => {
                let _ = chart.account.try_reverse_position(Bracket::none());
            }
            Turn::Pump => chart.pump(),
            Turn::Fill(most) if queued => chart.exchange.fill(0, most),
            Turn::Torn(most, before) if queued => chart.torn(0, most, before),
            Turn::Drop if queued => chart.exchange.drop_rest(0),
            Turn::Arm(answer) => chart.exchange.answers.push_back(answer),
            Turn::Link { executed, same } => chart.drop_link(executed, same),
            Turn::Reverse | Turn::Fill(_) | Turn::Torn(..) | Turn::Drop => {}
        }
        if chart.exchange.net.abs() > net {
            break;
        }
    }
    chart.settle();
    let (held, shown) = chart.end();
    let real = chart.account.route_kind() == Route::Real;
    if held.abs() <= net && (!real || held == shown) {
        return Ok(());
    }
    let log = chart.exchange.log.join(", ");
    Err(format!("ends {held}, shown {shown}, real {real}: {log}"))
}

#[test]
fn whatever_happens_reverse_alone_never_opens_a_larger_position() {
    let turns = (1_i64..=3, prop::collection::vec(turn(true), 1..16));
    random::try_all("reverse", 3, 1_000, &turns, |(net, turns)| {
        turned(*net, turns)
    });
}

/// The same without the reads torn by a fill.
#[test]
fn whatever_happens_between_whole_reads_reverse_never_opens_a_larger_position() {
    let turns = (1_i64..=3, prop::collection::vec(turn(false), 1..16));
    random::try_all("reverse, whole reads", 3, 1_000, &turns, |(net, turns)| {
        turned(*net, turns)
    });
}

/// An order in doubt that only the trader's word can end, with no price yet,
/// or with a journal that cannot be written: he can always exit, and he is
/// not kept out for good.
#[test]
fn a_trader_in_doubt_can_always_exit_and_is_not_kept_out() {
    let mut wrong = Vec::new();
    for (priced, journal) in [(true, true), (false, true), (true, false)] {
        let case = format!("price {priced}, journal {journal}");
        let mut chart = if priced {
            Chart::long_on_real(1, false)
        } else {
            Chart::before_the_first_print(1, false)
        };
        chart.exchange.comments = Comments::NoField;
        let folder = (chart.dir.path()).join(quantick_paper::account::BROKER_TRADES_FOLDER);
        if !journal {
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::write(&folder, "a file, not a folder").expect("written");
        }
        chart.exchange.answers.push_back(Answer::Code(10012, None));
        let buy = OrderIntent::market(Side::Buy, Decimal::ONE);
        let sent = chart.account.try_place_intent(buy);
        for _ in 0..20 {
            chart.pump();
        }
        let sent_so_far = chart.exchange.log.len();
        let reverse = chart.account.try_reverse_position(Bracket::none());
        chart.pump();
        if chart.exchange.log.len() != sent_so_far {
            wrong.push(format!("{case}: a Reverse went out in doubt: {reverse:?}"));
        }
        let block = chart.account.entry_block();
        let revision = (chart.account.broker()).map(|venue| venue.reconcile().revision);
        let port = &mut OneTab(&mut chart.account);
        let acked = (chart.desk).ack(
            port,
            Actor::Trader,
            revision.expect("a venue"),
            chart.now_ms,
        );
        let after = chart.account.entry_block();
        random::log(&format!(
            "IN DOUBT, {case}: sent {}, blocked {block:?}, acknowledged {acked:?}, then {after:?}",
            sent.is_ok()
        ));
        if after.is_some() {
            wrong.push(format!("{case}: kept out: {acked:?}"));
        }
        let _ = chart.account.flatten();
        chart.settle();
        if chart.end() != (0, 0) {
            wrong.push(format!("{case}: ends {:?}", chart.end()));
        }
        if after.is_some() && !priced {
            // The market opens.
            chart.print(OPENED);
            chart.pump();
            let revision = (chart.account.broker()).map(|venue| venue.reconcile().revision);
            let port = &mut OneTab(&mut chart.account);
            let acked = (chart.desk).ack(
                port,
                Actor::Trader,
                revision.expect("a venue"),
                chart.now_ms,
            );
            random::log(&format!("IN DOUBT, {case}, after a price: {acked:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Every read half of a fill for seconds on end, and Reverse: refused or
/// not, it never leaves more than he held, the other way.
#[test]
fn a_reverse_among_states_half_read_for_long_never_opens_a_larger_position() {
    let mut wrong = Vec::new();
    for after in [2, 8, 11, 13, 16, 20] {
        for most in [1, 3] {
            let mut chart = Chart::long_on_real(100, false);
            for _ in 0..after {
                chart.exchange.torn_part(most, false);
                chart.frame();
            }
            let (held, shown) = chart.end();
            let taken = chart.account.try_reverse_position(Bracket::none());
            chart.settle();
            let (net, end_shown) = chart.end();
            let line = format!(
                "REVERSE HALF READ after {} ms, by {most}: held {held}, shown {shown}, taken {}, ends {net}, shown {end_shown}",
                after * 500,
                taken.is_ok()
            );
            random::log(&line);
            if net.abs() > held.max(0) || net != end_shown {
                wrong.push(line);
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
