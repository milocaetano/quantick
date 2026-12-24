//! An exit pressed while an order is still on its way: over an exchange behind
//! the fake bridge, the account ends flat and nothing opens the other side.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_broker_mt5::fake::{FakeBridge, FakeBridgeHandle};
use quantick_broker_mt5::machine::EXIT_WAITS;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::Side;
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, RejectReason, TradingVenue, VenueEvent, VenueNotice,
    VenueRequest,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Value, json};

const MAGIC: u64 = 7_710_001;
const START: i64 = 1_800_000_000_000;

/// The terminal and the exchange: a market order is accepted at once and
/// fills when [`Self::fill`] says. A close is built as the bridge builds it,
/// against the position the terminal lists at that moment.
struct Exchange {
    bridge: FakeBridgeHandle,
    net: i64,
    position: u64,
    tickets: u64,
    /// Accepted and not filled: ticket, signed quantity.
    queue: Vec<(u64, i64)>,
    deals: Vec<Value>,
    closed: Vec<Value>,
    /// The bridge never answers a submit: the order is executed or it is not.
    mute: Option<bool>,
    /// The terminal is logged out: it names no account and lists nothing.
    logged_out: bool,
    /// What was asked, in short.
    log: Vec<String>,
}

impl Exchange {
    fn ticket(&mut self) -> u64 {
        self.tickets += 1;
        self.tickets
    }

    /// Answer what was sent.
    fn accept(&mut self) {
        for request in self.bridge.take_sent() {
            let ask = |key: &str| request[key].as_str().unwrap().parse::<i64>().unwrap();
            let signed = match request["type"].as_str().unwrap() {
                "submit" if request["side"] == "buy" => ask("volume"),
                "submit" => -ask("volume"),
                "close" if self.net == 0 || request["position"] != self.position => {
                    self.log.push("close refused".into());
                    let error = "position is not open: nothing to close";
                    let id = &request["id"];
                    let line = json!({"type": "reply", "id": id, "retcode": null, "error": error});
                    self.bridge.push(&line);
                    continue;
                }
                "close" => -self.net.signum() * ask("volume").min(self.net.abs()),
                "cancel" => {
                    let ticket = request["order"].as_u64().unwrap();
                    let queued = self.queue.iter().position(|(of, _)| *of == ticket);
                    self.log.push(format!("cancel {}", queued.is_some()));
                    if let Some(at) = queued {
                        self.queue.remove(at);
                        self.closed
                            .push(json!({"ticket": ticket, "state": "canceled"}));
                    }
                    self.reply(
                        &request,
                        if queued.is_some() { 10009 } else { 10013 },
                        ticket,
                    );
                    continue;
                }
                _ => {
                    self.reply(&request, 10009, 0);
                    continue;
                }
            };
            let ticket = self.ticket();
            self.log
                .push(format!("{} {signed}", request["type"].as_str().unwrap()));
            let mute = self.mute.filter(|_| request["type"] == "submit");
            if mute != Some(false) {
                self.queue.push((ticket, signed));
            }
            if mute.is_none() {
                self.reply(&request, 10009, ticket);
            }
        }
    }

    fn reply(&self, request: &Value, retcode: i64, order: u64) {
        self.bridge.push(&json!({
            "type": "reply", "id": request["id"], "retcode": retcode, "comment": "said",
            "order": order, "deal": 0, "volume": "0", "price": "0", "cached": false,
        }));
    }

    fn fill(&mut self) {
        for (order, signed) in std::mem::take(&mut self.queue) {
            let before = self.net;
            self.net += signed;
            let entry = match before {
                0 => "in",
                held if held.signum() == signed.signum() => "in",
                _ if self.net != 0 && self.net.signum() != before.signum() => "inout",
                _ => "out",
            };
            let deal = self.ticket();
            if entry == "inout" || before == 0 {
                self.position = order;
            }
            self.deals.push(json!({
                "ticket": deal, "order": order, "position_id": self.position,
                "side": if signed > 0 { "buy" } else { "sell" }, "entry": entry,
                "reason": "expert", "volume": signed.abs().to_string(), "price": "10000",
                "magic": MAGIC, "time_msc": 0,
            }));
            self.closed
                .push(json!({"ticket": order, "state": "filled"}));
        }
    }

    /// The state as the bridge sends it, with the market orders not filled.
    fn state(&mut self) {
        if self.logged_out {
            return self.bridge.push(&json!({
                "type": "state", "symbol": "WINZ26", "account": null, "positions": [],
                "orders": [], "deals": [], "closed_orders": [],
            }));
        }
        let resting: Vec<Value> = (self.queue.iter())
            .map(|(ticket, signed)| {
                json!({
                    "ticket": ticket, "side": if *signed > 0 { "buy" } else { "sell" },
                    "kind": "market", "volume": signed.abs().to_string(), "price": "10000",
                    "sl": null, "tp": null, "magic": MAGIC, "time_msc": 0,
                })
            })
            .collect();
        let position = json!({
            "ticket": self.position, "side": if self.net > 0 { "buy" } else { "sell" },
            "volume": self.net.abs().to_string(), "price_open": "10000",
            "sl": null, "tp": null, "magic": MAGIC, "time_msc": 0,
        });
        self.bridge.push(&json!({
            "type": "state", "symbol": "WINZ26",
            "account": {
                "login": 1, "server": "Broker-DEMO", "company": "Broker Ltd",
                "trade_mode": "demo", "margin_mode": "exchange", "balance": "1000.00",
                "currency": "BRL",
            },
            "positions": if self.net == 0 { vec![] } else { vec![position] },
            "orders": resting, "deals": std::mem::take(&mut self.deals),
            "closed_orders": std::mem::take(&mut self.closed),
        }));
    }
}

/// The venue, the exchange behind it, and everything the venue said.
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
            symbol: "WINZ26".into(),
            magic: MAGIC,
            deviation_points: 10,
            session_tag: "s1".into(),
        };
        let venue = Mt5Venue::new(config, Box::new(link));
        bridge.connect("bridge-1");
        let mut desk = Self {
            venue,
            exchange: Exchange {
                bridge,
                net,
                position: 77,
                tickets: 900,
                queue: Vec::new(),
                deals: Vec::new(),
                closed: Vec::new(),
                mute: None,
                logged_out: false,
                log: Vec::new(),
            },
            now: START,
            said: Vec::new(),
        };
        desk.settle();
        assert_eq!(desk.net(), net);
        desk
    }

    /// A market order: bought positive, sold negative.
    fn order(&mut self, signed: i64) {
        let side = if signed > 0 { Side::Buy } else { Side::Sell };
        let intent = OrderIntent::market(side, Decimal::from(signed.abs()));
        self.said.extend(self.venue.submit(intent));
    }

    fn exit(&mut self, exit: Exit) {
        let events = match exit {
            Exit::Close => self.venue.close(CloseAmount::All),
            Exit::Flatten => self.venue.flatten(),
        };
        self.said.extend(events);
    }

    fn poll(&mut self) {
        self.now += 100;
        let events = BrokerVenue::poll(&mut self.venue);
        self.said.extend(events);
        let events = BrokerVenue::tick(&mut self.venue, self.now);
        self.said.extend(events);
    }

    /// What was sent reaches the exchange and rests there unfilled.
    fn accept(&mut self) {
        self.exchange.accept();
        self.exchange.state();
        self.poll();
    }

    /// Everything sent is accepted, filled and read back, a few rounds over.
    fn settle(&mut self) {
        for _ in 0..5 {
            self.exchange.accept();
            self.exchange.fill();
            self.exchange.state();
            self.poll();
        }
    }

    fn log(&self) -> String {
        self.exchange.log.join(", ")
    }

    fn net(&self) -> i64 {
        let shown = self.venue.position().map_or(0, |open| {
            let quantity = open.quantity.to_i64().unwrap();
            if open.side == Side::Buy {
                quantity
            } else {
                -quantity
            }
        });
        assert_eq!(shown, self.exchange.net, "the venue shows what is held");
        shown
    }
}

#[derive(Debug, Clone, Copy)]
enum Exit {
    Close,
    Flatten,
}

/// The part no order on its way can take leaves at once; the rest follows
/// that order. Pressed twice, it still sends each part once.
#[test]
fn an_exit_ends_flat_whatever_the_order_on_its_way_does() {
    for (start, first, now, rest) in [
        (10, -1, ", close -9", ""),
        (1, 1, ", close -1", ", close -1"),
        (1, -2, "", ", close 1"),
        (-1, 2, "", ", close -1"),
        (1, -1, "", ""),
        (3, -5, "", ", close 2"),
        (0, 1, "", ", close -1"),
    ] {
        for exit in [Exit::Close, Exit::Flatten] {
            for accepted in [false, true] {
                if start == 0 && matches!(exit, Exit::Close) {
                    // Nothing is shown to close yet: only Flatten waits.
                    continue;
                }
                let case = format!("{start} then {first}, {exit:?}, accepted {accepted}");
                let mut desk = Desk::new(start);
                desk.order(first);
                if accepted {
                    desk.accept();
                }
                desk.said.clear();
                desk.exit(exit);
                assert_eq!(
                    desk.said,
                    [VenueEvent::Notice(VenueNotice::ExitWaits)],
                    "{case}: the wait is said"
                );
                assert!(desk.venue.exit_waits() && !desk.venue.is_idle(), "{case}");
                desk.exit(exit);
                desk.order(1);
                let blocked = VenueEvent::Rejected(RejectReason::Blocked(EXIT_WAITS));
                assert_eq!(desk.said[1..], [blocked.clone(), blocked], "{case}");
                desk.accept();
                assert_eq!(desk.log(), format!("submit {first}{now}"), "{case}");
                desk.settle();
                assert_eq!(desk.log(), format!("submit {first}{now}{rest}"), "{case}");
                assert_eq!(desk.net(), 0, "{case}");
                assert!(desk.venue.is_idle(), "{case}");
                assert_eq!(BrokerVenue::entry_block(&desk.venue), None, "{case}");
            }
        }
    }
}

/// With nothing on its way an exit is what it was: whole, at once, once.
#[test]
fn an_exit_with_nothing_on_its_way_is_sent_whole() {
    for (first, second) in [
        (Exit::Close, Exit::Close),
        (Exit::Flatten, Exit::Flatten),
        (Exit::Close, Exit::Flatten),
    ] {
        let mut desk = Desk::new(2);
        desk.exit(first);
        desk.exit(second);
        assert_eq!(
            desk.venue.exit_waits(),
            matches!(second, Exit::Flatten),
            "a Flatten also closes what the first close may leave"
        );
        desk.settle();
        assert!(!desk.venue.exit_waits());
        assert_eq!(desk.log(), "close -2");
        assert_eq!(desk.net(), 0);
    }
}

/// An order refused leaves the position as it was: all of it is closed.
#[test]
fn a_refused_order_ends_the_wait() {
    let mut desk = Desk::new(1);
    desk.order(-2);
    desk.exit(Exit::Flatten);
    let sent = desk.exchange.bridge.take_sent();
    let submit = sent.iter().find(|line| line["type"] == "submit").unwrap();
    desk.exchange.reply(submit, 10019, 0);
    desk.poll();
    desk.settle();
    assert_eq!(desk.log(), "close -1");
    assert_eq!(desk.net(), 0);
}

/// An order the bridge never answers: after six seconds it is unknown, and
/// the exit closes what the broker then shows.
#[test]
fn an_answer_that_never_comes_does_not_hold_the_exit() {
    for (executed, rest) in [(false, ", close -1"), (true, ", close 1")] {
        let mut desk = Desk::new(1);
        desk.exchange.mute = Some(executed);
        desk.order(-2);
        desk.exit(Exit::Flatten);
        for second in 0..9 {
            desk.now += 1_000;
            desk.accept();
            if second < 4 {
                assert_eq!(desk.log(), "submit -2", "it waits");
            }
        }
        desk.settle();
        assert_eq!(desk.log(), format!("submit -2{rest}"));
        assert_eq!(desk.net(), 0);
        let unknown = |event: &&VenueEvent| {
            matches!(
                event,
                VenueEvent::Notice(VenueNotice::OutcomeUnknown { .. })
            )
        };
        assert_eq!(desk.said.iter().filter(unknown).count(), 1);
        assert!(!desk.venue.exit_waits());
    }
}

/// The link breaks with the order at the exchange and comes back in time: the
/// exit is finished on what the broker shows then.
#[test]
fn a_link_lost_during_the_wait_finishes_the_exit_when_it_is_back() {
    let mut desk = Desk::new(1);
    desk.order(-2);
    desk.exit(Exit::Flatten);
    desk.exchange.accept();
    desk.exchange.bridge.disconnect();
    desk.now += 3_000;
    desk.poll();
    assert!(
        desk.said
            .contains(&VenueEvent::Notice(VenueNotice::LinkLost))
    );
    assert!(desk.venue.exit_waits());
    desk.exchange.bridge.connect("bridge-1");
    desk.settle();
    desk.settle();
    assert_eq!(desk.log(), "submit -2, close 1");
    assert_eq!(desk.net(), 0);
}

/// The bridge reads the position before the deals: a fill can arrive beside
/// the position from before it, and the exit is not sized on that one.
#[test]
fn an_exit_is_not_sized_on_a_position_older_than_the_fill() {
    let mut desk = Desk::new(1);
    desk.order(-2);
    desk.accept();
    desk.exit(Exit::Flatten);
    let before = (desk.exchange.net, desk.exchange.position);
    desk.exchange.fill();
    let after = (desk.exchange.net, desk.exchange.position);
    (desk.exchange.net, desk.exchange.position) = before;
    desk.exchange.state();
    desk.poll();
    (desk.exchange.net, desk.exchange.position) = after;
    desk.exchange.accept();
    assert_eq!(desk.log(), "submit -2", "not on the old position");
    desk.settle();
    assert_eq!(desk.log(), "submit -2, close 1");
    assert_eq!(desk.net(), 0);
}

/// The same with only part of the order filled: the part closed at once is
/// sized on the fill, not on the older position beside it.
#[test]
fn the_part_closed_at_once_counts_a_fill_the_position_does_not_show_yet() {
    let mut desk = Desk::new(10);
    desk.order(-3);
    desk.accept();
    let ticket = desk.exchange.queue[0].0;
    desk.exchange.queue[0].1 = -1;
    desk.exchange.fill();
    desk.exchange.queue.push((ticket, -2));
    desk.exchange.closed.clear();
    desk.exchange.net = 10;
    desk.exchange.state();
    desk.poll();
    desk.exchange.net = 9;
    desk.exit(Exit::Flatten);
    desk.exchange.accept();
    assert_eq!(desk.log(), "submit -3, close -7");
    desk.settle();
    assert_eq!(desk.net(), 0);
}

/// A waiting exit belongs to its symbol: it is dropped with it, and said.
#[test]
fn a_waiting_exit_is_never_sent_for_another_symbol() {
    let mut desk = Desk::new(1);
    desk.order(-2);
    desk.accept();
    desk.exit(Exit::Flatten);
    let events = Mt5Venue::set_symbol(&mut desk.venue, "WDOF27");
    assert!(events.contains(&VenueEvent::Notice(VenueNotice::ExitDropped)));
    assert!(!desk.venue.exit_waits());
}

/// Part of a position that an order on its way may already take off is
/// refused with the reason; with nothing crossing, it is sent.
#[test]
fn a_partial_close_never_crosses_an_order_on_its_way() {
    for (first, sent) in [(-2, "submit -2"), (1, "submit 1, close -1")] {
        let mut desk = Desk::new(1);
        desk.order(first);
        desk.accept();
        let half = CloseAmount::Partial(Decimal::ONE);
        desk.said.extend(desk.venue.close(half));
        desk.accept();
        assert_eq!(desk.log(), sent);
        assert!(!desk.venue.exit_waits());
    }
}

/// Dropped while the link was down, an accepted order or close is never
/// reported again: it is given up as unknown, and the exit is not lost.
#[test]
fn an_order_that_ended_unreported_does_not_hold_the_exit() {
    for close in [false, true] {
        let mut desk = Desk::new(1);
        if close {
            desk.exit(Exit::Close);
        } else {
            desk.order(-1);
        }
        desk.accept();
        desk.exchange.queue.clear();
        desk.exchange.log.clear();
        desk.exchange.bridge.disconnect();
        desk.poll();
        desk.exchange.bridge.connect("bridge-1");
        desk.exchange.accept();
        desk.exchange.state();
        desk.poll();
        if !close {
            desk.exit(Exit::Flatten);
        }
        for _ in 0..8 {
            desk.now += 1_000;
            desk.accept();
        }
        assert_eq!(desk.venue.in_flight(), usize::from(!close), "{close}");
        if close {
            desk.exit(Exit::Flatten);
        }
        desk.settle();
        assert_eq!(desk.log(), "close -1", "{close}");
        assert_eq!(desk.net(), 0);
        assert!(desk.venue.is_idle());
    }
}

/// A terminal logged out lists nothing: the order is still waited for.
#[test]
fn a_log_out_during_the_wait_gives_up_nothing() {
    let mut desk = Desk::new(1);
    desk.order(-2);
    desk.accept();
    desk.exit(Exit::Flatten);
    desk.exchange.logged_out = true;
    for _ in 0..4 {
        desk.now += 1_000;
        desk.exchange.state();
        desk.poll();
    }
    desk.exchange.logged_out = false;
    for _ in 0..3 {
        desk.accept();
    }
    assert_eq!(desk.log(), "submit -2", "it still waits");
    desk.settle();
    assert_eq!(desk.log(), "submit -2, close 1");
    assert_eq!(desk.net(), 0);
    let unknown = |event: &VenueEvent| {
        matches!(
            event,
            VenueEvent::Notice(VenueNotice::OutcomeUnknown { .. })
        )
    };
    assert!(!desk.said.iter().any(unknown), "{:?}", desk.said);
}

/// An order whose answer was lost fills in parts: the exit waits for all.
#[test]
fn an_unknown_order_filled_in_parts_holds_the_exit_until_it_is_done() {
    let mut desk = Desk::new(0);
    desk.exchange.mute = Some(true);
    desk.order(3);
    desk.exchange.accept();
    desk.exchange.bridge.disconnect();
    desk.poll();
    desk.exchange.bridge.connect("bridge-2");
    desk.accept();
    desk.exit(Exit::Flatten);
    let ticket = desk.exchange.queue[0].0;
    for left in [2, 1] {
        desk.exchange.queue[0].1 = 1;
        desk.exchange.fill();
        desk.exchange.closed.clear();
        desk.exchange.queue.push((ticket, left));
        desk.exchange.state();
        desk.poll();
        desk.exchange.bridge.take_sent();
        assert!(desk.venue.exit_waits(), "{left} left");
    }
    for _ in 0..7 {
        desk.now += 1_000;
        desk.exchange.state();
        desk.poll();
    }
    desk.settle();
    assert_eq!(desk.log(), "submit 3, close -3");
    assert_eq!(desk.net(), 0);
}

/// The terminal timed out: the order may still show up, so the exit does not
/// finish on that answer.
#[test]
fn a_timeout_is_not_read_as_a_refusal() {
    let mut desk = Desk::new(1);
    desk.order(-1);
    desk.exit(Exit::Flatten);
    let sent = desk.exchange.bridge.take_sent();
    let submit = sent.iter().find(|line| line["type"] == "submit").unwrap();
    desk.exchange.reply(submit, 10012, 0);
    desk.poll();
    desk.accept();
    desk.accept();
    assert_eq!(desk.log(), "", "it waits");
    // It did go out.
    desk.exchange.queue.push((950, -1));
    desk.settle();
    assert_eq!(desk.log(), "");
    assert_eq!(desk.net(), 0);
    for _ in 0..8 {
        desk.now += 1_000;
        desk.accept();
    }
    assert!(desk.venue.is_idle());
}

/// A close partly filled beside the position from before it: the next one is
/// sized on the fill.
#[test]
fn a_close_beside_a_partly_filled_one_never_takes_more_than_is_held() {
    let mut desk = Desk::new(10);
    desk.said
        .extend(desk.venue.close(CloseAmount::Partial(Decimal::from(5))));
    desk.accept();
    let ticket = desk.exchange.queue[0].0;
    desk.exchange.queue[0].1 = -3;
    desk.exchange.fill();
    desk.exchange.closed.clear();
    desk.exchange.queue.push((ticket, -2));
    desk.exchange.net = 10;
    desk.exchange.state();
    desk.poll();
    desk.exchange.net = 7;
    desk.exit(Exit::Close);
    desk.exchange.accept();
    assert_eq!(desk.log(), "close -5, close -5");
    desk.settle();
    assert_eq!(desk.net(), 0);
}

/// A close answered after the symbol changed is not the new symbol's.
#[test]
fn a_close_answered_after_a_symbol_change_holds_nothing() {
    let mut desk = Desk::new(1);
    desk.exit(Exit::Close);
    let _ = Mt5Venue::set_symbol(&mut desk.venue, "WDOF27");
    desk.exchange.accept();
    desk.poll();
    assert_eq!(desk.venue.in_flight(), 0);
}

/// A limit the bridge has not answered yet may fill at once: it counts too.
#[test]
fn an_unanswered_limit_is_on_its_way() {
    let mut desk = Desk::new(1);
    let limit = OrderIntent::limit(Side::Sell, Decimal::ONE, Decimal::from(10_000));
    desk.said.extend(desk.venue.submit(limit));
    desk.exit(Exit::Flatten);
    let sent = desk.exchange.bridge.take_sent();
    assert!(desk.venue.exit_waits());
    assert!(sent.iter().all(|line| line["type"] != "close"));
}

/// What Reverse asks before it sizes itself: an unanswered limit and an order
/// that timed out are still on their way, the second for six seconds.
#[test]
fn an_unanswered_limit_and_a_timed_out_order_are_in_flight() {
    let mut desk = Desk::new(1);
    let limit = OrderIntent::limit(Side::Sell, Decimal::ONE, Decimal::from(10_000));
    desk.said.extend(desk.venue.submit(limit));
    assert_eq!(desk.venue.in_flight(), 1);
    let sent = desk.exchange.bridge.take_sent();
    desk.exchange.reply(&sent[0], 10008, 940);
    desk.poll();
    assert_eq!(desk.venue.in_flight(), 0, "it rests");

    desk.order(-2);
    let sent = desk.exchange.bridge.take_sent();
    desk.exchange.reply(&sent[0], 10012, 0);
    desk.poll();
    assert_eq!(desk.venue.in_flight(), 1, "it may still go out");
    for _ in 0..7 {
        desk.now += 1_000;
        desk.exchange.state();
        desk.poll();
    }
    assert_eq!(desk.venue.in_flight(), 0);
}

/// A limit fills just before its cancel, and the first state after that shows
/// neither the order nor its deal nor the new position: the exit still waits.
#[test]
fn a_limit_that_left_the_list_before_its_deal_is_waited_for() {
    for start in [0, 1] {
        let mut desk = Desk::new(start);
        let limit = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(10_000));
        desk.said.extend(desk.venue.submit(limit));
        desk.accept();
        desk.exit(Exit::Flatten);
        let before = (desk.exchange.net, desk.exchange.position);
        desk.exchange.fill();
        // The cancel comes too late and is refused.
        desk.exchange.accept();
        let after = (desk.exchange.net, desk.exchange.position);
        let deals = std::mem::take(&mut desk.exchange.deals);
        (desk.exchange.net, desk.exchange.position) = before;
        desk.exchange.state();
        desk.poll();
        assert!(desk.venue.exit_waits(), "from {start}");
        (desk.exchange.net, desk.exchange.position) = after;
        desk.exchange.deals = deals;
        desk.settle();
        assert_eq!(desk.net(), 0, "from {start}: {}", desk.log());
        assert!(desk.venue.is_idle());
    }
}

/// A close executed as the bridge restarted, its answer lost, fills after a
/// new order on the same side was sent: its deal is not the new order's.
#[test]
fn a_lost_closes_deal_is_not_taken_for_a_new_order() {
    for seconds in [1, 7] {
        let mut desk = Desk::new(1);
        desk.exit(Exit::Close);
        assert_eq!(desk.exchange.bridge.take_sent().len(), 1);
        desk.exchange.bridge.disconnect();
        desk.poll();
        desk.exchange.bridge.connect("bridge-2");
        desk.poll();
        for _ in 0..seconds {
            desk.now += 1_000;
            desk.accept();
        }
        desk.order(-1);
        desk.exchange.queue.push((950, -1));
        desk.exchange.fill();
        desk.exchange.state();
        desk.poll();
        let mut entries = Vec::new();
        desk.venue.in_flight_entries(&mut entries);
        assert_eq!(entries.len(), 1, "after {seconds} s it is still on its way");
        desk.exit(Exit::Flatten);
        for _ in 0..7 {
            desk.now += 1_000;
            desk.settle();
        }
        assert_eq!(desk.net(), 0, "after {seconds} s: {}", desk.log());
        assert!(desk.venue.is_idle());
    }
}

/// A fill read beside the position from before it: until the next state a
/// Reverse would be sized on the old position, so the fill is in flight.
#[test]
fn a_fill_only_half_read_is_in_flight() {
    let mut desk = Desk::new(1);
    desk.order(-2);
    desk.accept();
    let before = (desk.exchange.net, desk.exchange.position);
    desk.exchange.fill();
    let after = (desk.exchange.net, desk.exchange.position);
    (desk.exchange.net, desk.exchange.position) = before;
    desk.exchange.state();
    desk.poll();
    assert_eq!(desk.venue.in_flight(), 1);
    (desk.exchange.net, desk.exchange.position) = after;
    desk.exchange.state();
    desk.poll();
    assert_eq!(desk.venue.in_flight(), 0);
    assert_eq!(desk.net(), -1);
}

/// Every state brings deals and a position they never explain. An exit takes
/// each for half a fill, but for six seconds, not for as long as they come.
#[test]
fn deals_that_never_explain_the_position_do_not_hold_the_exit() {
    let mut desk = Desk::new(1);
    desk.exchange.net = 2;
    for second in 0..12 {
        for (side, entry) in [("buy", "in"), ("sell", "out")] {
            let (deal, order) = (desk.exchange.ticket(), desk.exchange.ticket());
            desk.exchange.deals.push(json!({
                "ticket": deal, "order": order, "position_id": 77, "side": side,
                "entry": entry, "reason": "client", "volume": "1", "price": "10000",
                "magic": MAGIC, "time_msc": 0,
            }));
        }
        desk.now += 1_000;
        desk.exchange.accept();
        desk.exchange.fill();
        desk.exchange.state();
        desk.poll();
        if second == 0 {
            desk.exit(Exit::Flatten);
            assert!(desk.venue.exit_waits());
        }
        if second < 4 {
            assert!(desk.venue.exit_waits(), "after {second} s");
        }
    }
    assert!(!desk.venue.exit_waits());
    let changing = VenueEvent::Notice(VenueNotice::CloseWhileChanging);
    assert!(desk.said.contains(&changing), "{:?}", desk.said);
    assert_eq!(desk.log(), "close -1, close -1");
    assert_eq!(desk.net(), 0);
}

/// A close accepted without a ticket that never fills: nothing at the broker
/// tells its end, so after six seconds it is said to be unknown.
#[test]
fn a_close_without_a_ticket_that_never_fills_is_said() {
    for fills in [false, true] {
        let mut desk = Desk::new(1);
        desk.exit(Exit::Close);
        let sent = desk.exchange.bridge.take_sent();
        desk.exchange.reply(&sent[0], 10009, 0);
        desk.poll();
        if fills {
            desk.exchange.queue.push((950, -1));
            desk.exchange.fill();
        }
        for _ in 0..8 {
            desk.now += 1_000;
            desk.exchange.state();
            desk.poll();
        }
        let unknown = VenueEvent::Notice(VenueNotice::OutcomeUnknown {
            request: VenueRequest::Close,
            id: None,
        });
        assert_eq!(desk.said.contains(&unknown), !fills, "{:?}", desk.said);
        assert_eq!(desk.net(), i64::from(!fills));
        assert_eq!(desk.venue.in_flight(), 0);
    }
}

/// A fill half read before an outage and another after it: the second is not
/// taken for whole because the first is old.
#[test]
fn a_half_read_fill_after_an_outage_is_a_new_one() {
    let mut desk = Desk::new(1);
    desk.order(-2);
    desk.order(-3);
    desk.accept();
    for outage in [true, false] {
        let mut later = desk.exchange.queue.split_off(1);
        let before = (desk.exchange.net, desk.exchange.position);
        desk.exchange.fill();
        let after = (desk.exchange.net, desk.exchange.position);
        desk.exchange.queue.append(&mut later);
        (desk.exchange.net, desk.exchange.position) = before;
        desk.exchange.state();
        desk.poll();
        (desk.exchange.net, desk.exchange.position) = after;
        let left = desk.exchange.queue.len();
        assert_eq!(desk.venue.in_flight(), left + 1, "outage next: {outage}");
        if outage {
            desk.exchange.bridge.disconnect();
            desk.poll();
            desk.now += 10_000;
            desk.poll();
            desk.exchange.bridge.connect("bridge-1");
            desk.poll();
            desk.exchange.accept();
        }
    }
    desk.exchange.state();
    desk.poll();
    assert_eq!(desk.venue.in_flight(), 0);
    assert_eq!(desk.net(), -4);
}

/// Long 3, a sell in doubt, and a close taken without a ticket that the
/// exchange drops. The sell fills late: its deal is not taken for the close's.
#[test]
fn a_late_deal_of_a_doubted_order_does_not_hide_a_dropped_close() {
    let mut desk = Desk::new(3);
    desk.order(-1);
    let sent = desk.exchange.bridge.take_sent();
    desk.exchange.reply(&sent[0], 10012, 0);
    desk.poll();
    let one = CloseAmount::Partial(Decimal::ONE);
    desk.said.extend(desk.venue.close(one));
    let sent = desk.exchange.bridge.take_sent();
    assert_eq!(sent.len(), 1);
    desk.exchange.reply(&sent[0], 10009, 0);
    desk.poll();
    desk.exchange.queue.push((950, -1));
    desk.exchange.fill();
    for _ in 0..8 {
        desk.now += 1_000;
        desk.exchange.state();
        desk.poll();
    }
    let unknown = VenueEvent::Notice(VenueNotice::OutcomeUnknown {
        request: VenueRequest::Close,
        id: None,
    });
    assert!(desk.said.contains(&unknown), "{:?}", desk.said);
    assert_eq!(desk.net(), 2);
}

/// The stop's deal is listed late and explains the position while a buy is on
/// its way. The buy, half read, then differs by as much as the stop did.
#[test]
fn a_difference_explained_late_does_not_hide_the_next_half_read_fill() {
    let mut desk = Desk::new(2);
    desk.exchange.net = 0;
    desk.exchange.state();
    desk.poll();
    desk.order(2);
    desk.exchange.deals.push(json!({
        "ticket": 801, "order": 800, "position_id": 77, "side": "sell", "entry": "out",
        "reason": "sl", "volume": "2", "price": "10000", "magic": MAGIC, "time_msc": 0,
    }));
    desk.accept();
    desk.exchange.fill();
    desk.exchange.net = 0;
    desk.exchange.state();
    desk.poll();
    desk.exchange.net = 2;
    assert_eq!(desk.venue.in_flight(), 1, "half read");
    desk.exit(Exit::Flatten);
    desk.settle();
    assert_eq!(desk.net(), 0, "{}", desk.log());
    assert!(desk.venue.is_idle());
}
