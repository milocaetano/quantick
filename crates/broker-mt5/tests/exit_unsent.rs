//! An exit that was refused, dropped by the broker or ended unsent stands in the
//! Trading panel until the trader acknowledges it or a later exit is carried out.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_engine::Side;
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, TradeOrigin, TradingVenue, VenueEvent, VenueNotice,
};
use serde_json::json;
use support::{LOGIN, MAGIC, SYMBOL, Snapshot, deal, dec, notices, order, position, reply, venue};

struct Desk {
    venue: Mt5Venue,
    bridge: FakeBridgeHandle,
    /// Every close sent: its ticket and volume.
    closes: Vec<(u64, String)>,
    /// The bridge finds no position to close.
    finds_nothing: bool,
    said: Vec<VenueEvent>,
    now: i64,
}

fn long(net: i64) -> Snapshot {
    Snapshot::new().position(position(77, "buy", net, 124_000, MAGIC))
}

impl Desk {
    /// Long 2, its stop resting or not.
    fn new(stop: bool) -> Self {
        let (mut venue, bridge) = venue();
        bridge.connect("bridge-1");
        let first = if stop {
            long(2).order(order(501, "sell", "stop", 2, 123_000, MAGIC))
        } else {
            long(2)
        };
        bridge.push(&first.line());
        venue.poll();
        venue.tick(0);
        bridge.take_sent();
        assert!(venue.position_proven());
        Self {
            venue,
            bridge,
            closes: Vec::new(),
            finds_nothing: false,
            said: Vec::new(),
            now: 0,
        }
    }

    fn poll(&mut self) {
        let events = self.venue.poll();
        self.said.extend(events);
    }

    /// The bridge answers what was sent.
    fn answer(&mut self) {
        for line in self.bridge.take_sent() {
            let id = line["id"].as_str().unwrap();
            let close = line["type"] == "close";
            if close {
                let volume = line["volume"].as_str().unwrap().to_owned();
                (self.closes).push((line["position"].as_u64().unwrap(), volume));
            }
            let answer = if close && self.finds_nothing {
                json!({
                    "type": "reply", "id": id, "retcode": null,
                    "error": "position 77 is not open: nothing to close", "cached": false,
                })
            } else {
                reply(id, 10009, "done", line["order"].as_u64().unwrap_or(900))
            };
            self.bridge.push(&answer);
        }
        self.poll();
    }

    /// Two seconds later the bridge says `state`, and answers what it leads to.
    fn read(&mut self, state: &Snapshot) {
        self.now += 2_000;
        let events = self.venue.tick(self.now);
        self.said.extend(events);
        self.bridge.push(&state.line());
        self.poll();
        self.answer();
    }

    fn flatten(&mut self, by_hand: bool) {
        let events = if by_hand {
            self.venue.flatten_by_hand(&TradeOrigin::Trader, &[])
        } else {
            self.venue.flatten()
        };
        self.said.extend(events);
        self.answer();
    }

    fn told(&self, what: &VenueNotice) -> usize {
        let said = notices(&self.said);
        said.iter().filter(|said| *said == what).count()
    }

    fn lines(&self) -> Vec<String> {
        let report = self.venue.reconcile();
        let unsent = report.unacked().filter(|m| m.is_unsent());
        unsent.map(ToString::to_string).collect()
    }

    /// The Trading panel shows it, to be acknowledged.
    fn shown(&self) -> bool {
        self.venue.reconcile().unacked().any(|m| m.is_unsent())
    }

    fn accept(&mut self) {
        let revision = self.venue.reconcile().revision;
        self.venue.ack_reconcile(revision).unwrap();
    }

    fn refused(&self) -> bool {
        let refused = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
        self.said.iter().any(refused)
    }

    /// What was closed: ticket and volume.
    fn closed(&self) -> Vec<(u64, &str)> {
        let closes = self.closes.iter();
        closes.map(|(of, volume)| (*of, volume.as_str())).collect()
    }
}

/// A close goes out once a press. Refused, it stands in the panel, whatever is
/// said next, until he presses again or acknowledges it.
#[test]
fn a_refused_close_stands_in_the_panel_and_is_not_sent_again() {
    for (cancels, again) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut desk = Desk::new(cancels);
        let press = |desk: &mut Desk| {
            if cancels {
                return desk.flatten(false);
            }
            let events = desk.venue.close(CloseAmount::All);
            desk.said.extend(events);
            desk.answer();
        };
        desk.finds_nothing = true;
        press(&mut desk);
        for _ in 0..3 {
            desk.read(&long(2));
        }
        assert_eq!(desk.closed(), [(77, "2")]);
        assert!(desk.refused() && !desk.venue.exit_waits());
        assert_eq!(desk.venue.entry_block(), None);
        let report = desk.venue.reconcile();
        let line = report.unacked().next().unwrap().to_string();
        assert!(line.contains("nothing to close"), "{line}");
        assert!(line.contains(&format!("account {LOGIN}")), "{line}");
        assert_eq!(line.contains("may have no stop now"), cancels, "{line}");
        desk.finds_nothing = false;
        if again {
            press(&mut desk);
        } else {
            desk.accept();
        }
        assert!(!desk.shown());
        desk.read(&long(2));
        assert_eq!(desk.closes.len(), 1 + usize::from(again));
    }
}

/// The line refuses nothing: after a refused flatten he sells at market or sets
/// a new stop order.
#[test]
fn after_a_refused_flatten_every_order_still_goes_out() {
    let mut desk = Desk::new(true);
    desk.finds_nothing = true;
    desk.flatten(true);
    desk.read(&long(2));
    desk.read(&long(2));
    assert!(desk.shown());
    let sell = OrderIntent::market(Side::Sell, dec(2));
    let stop = OrderIntent::stop(Side::Sell, dec(2), dec(123_000));
    for intent in [sell, stop] {
        let events = desk.venue.submit(intent);
        let refused = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
        assert!(!events.iter().any(refused), "{events:?}");
        let sent = desk.bridge.take_sent();
        let submits = sent.iter().filter(|line| line["type"] == "submit");
        assert_eq!(submits.count(), 1, "{sent:?}");
        assert!(desk.shown());
    }
}

/// Pressed again, by the lock or by hand, while the terminal wrongly lists
/// nothing, no close goes out: the line stands. A flatten that takes a stop off
/// first and then ends on that list says so in it.
#[test]
fn a_press_that_sends_nothing_does_not_clear_the_line() {
    for (stop, by_hand) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut desk = Desk::new(stop);
        desk.finds_nothing = true;
        let events = desk.venue.close(CloseAmount::All);
        desk.said.extend(events);
        desk.answer();
        if stop {
            desk.flatten(by_hand);
            assert!(desk.shown(), "it waits for the cancel");
        }
        desk.read(&Snapshot::new());
        desk.read(&Snapshot::new());
        desk.flatten(by_hand);
        let report = desk.venue.reconcile();
        let line = report.unacked().find(|m| m.is_unsent());
        let line = line.expect("still there").to_string();
        assert_eq!(line.contains("may have no stop now"), stop, "{line}");
        desk.finds_nothing = false;
        desk.read(&long(2));
        desk.flatten(by_hand);
        assert!(!desk.shown(), "sent");
    }
}

/// He presses Close after a refused flatten: the stop it took off is still gone.
#[test]
fn a_close_refused_after_a_refused_flatten_still_says_that_the_stop_may_be_gone() {
    let mut desk = Desk::new(true);
    desk.finds_nothing = true;
    desk.flatten(true);
    for _ in 0..3 {
        desk.read(&long(2));
    }
    assert!(desk.shown());
    let events = desk.venue.close(CloseAmount::All);
    desk.said.extend(events);
    assert!(!desk.shown());
    desk.answer();
    let report = desk.venue.reconcile();
    let line = report.unacked().next().unwrap().to_string();
    assert!(line.contains("may have no stop now"), "{line}");
}

/// One line per symbol: a refusal on the next one neither takes the first line's
/// place nor its words.
#[test]
fn each_symbol_keeps_its_own_line() {
    let mut desk = Desk::new(true);
    desk.finds_nothing = true;
    desk.flatten(true);
    for _ in 0..3 {
        desk.read(&long(2));
    }
    let events = desk.venue.set_symbol("WDOF27");
    desk.said.extend(events);
    desk.answer();
    let mut other = Snapshot::new().position(position(88, "buy", 2, 5_000, MAGIC));
    other.symbol = "WDOF27".to_owned();
    desk.read(&other);
    desk.flatten(true);
    assert_eq!(desk.closed(), [(77, "2"), (88, "2")]);
    let lines = desk.lines();
    assert_eq!(lines.len(), 2, "{lines:?}");
    let stopless = lines.iter().filter(|line| line.contains("no stop now"));
    assert_eq!(stopless.count(), 1, "{lines:?}");
    desk.finds_nothing = false;
    desk.flatten(true);
    let lines = desk.lines();
    assert!(
        lines.len() == 1 && lines[0].contains("no stop now"),
        "{lines:?}"
    );
}

/// Refused only after the app gave up on the answer, or never received.
#[test]
fn a_refusal_that_comes_late_stands_too() {
    for (late, unknown) in [(true, false), (true, true), (false, true)] {
        let mut desk = Desk::new(false);
        let events = desk.venue.flatten();
        desk.said.extend(events);
        let sent = desk.bridge.take_sent();
        let id = sent.iter().find(|line| line["type"] == "close").unwrap()["id"].clone();
        if late {
            for _ in 0..5 {
                desk.now += 2_000;
                let events = desk.venue.tick(desk.now);
                desk.said.extend(events);
            }
        }
        assert!(desk.lines().is_empty());
        let mut answer = json!({
            "type": "reply", "id": id, "retcode": null,
            "error": "expired: not executed", "cached": false,
        });
        if unknown {
            answer["unknown"] = json!(true);
        }
        desk.bridge.push(&answer);
        desk.poll();
        assert_eq!(desk.lines().len(), 1, "late {late}, unknown {unknown}");
    }
}

/// The deal of his stop is taken for the close's own while the symbol was left
/// and shown again. The close is refused all the same.
#[test]
fn a_refusal_after_a_deal_was_counted_for_the_close_stands_too() {
    let mut desk = Desk::new(true);
    let events = desk.venue.close(CloseAmount::All);
    desk.said.extend(events);
    let sent = desk.bridge.take_sent();
    let id = sent.iter().find(|line| line["type"] == "close").unwrap()["id"].clone();
    for symbol in ["WDOF27", SYMBOL] {
        let events = desk.venue.set_symbol(symbol);
        desk.said.extend(events);
    }
    let sold = deal(910, 501, 77, "sell", "out", "expert", 2, 123_000);
    desk.bridge.push(&Snapshot::new().deal(sold).line());
    desk.poll();
    desk.bridge.push(&json!({
        "type": "reply", "id": id, "retcode": null,
        "error": "position 77 is not open: nothing to close", "cached": false,
    }));
    desk.poll();
    assert_eq!(desk.lines().len(), 1);
}

/// Flat, an entry and its stop resting: the flatten takes the stop, the entry
/// fills before its cancel, and the close of what it opened is refused.
#[test]
fn a_stop_taken_off_while_flat_is_missing_once_the_entry_fills() {
    let mut desk = Desk::new(false);
    let resting = || {
        let entry = order(501, "buy", "limit", 1, 123_500, MAGIC);
        let stop = order(502, "sell", "stop", 1, 123_000, MAGIC);
        Snapshot::new().order(entry).order(stop)
    };
    let sold = deal(909, 909, 77, "sell", "out", "client", 2, 124_000);
    desk.read(&resting().deal(sold));
    desk.read(&resting());
    assert!(desk.venue.position_proven());
    let events = desk.venue.flatten();
    desk.said.extend(events);
    let bought = deal(910, 501, 501, "buy", "in", "expert", 1, 123_500);
    let open = || Snapshot::new().position(position(501, "buy", 1, 123_500, MAGIC));
    desk.bridge.push(&open().deal(bought).line());
    for line in desk.bridge.take_sent() {
        let id = line["id"].as_str().unwrap();
        let code = if line["order"] == 501 { 10013 } else { 10009 };
        desk.bridge.push(&reply(id, code, "answered", 502));
    }
    desk.poll();
    desk.finds_nothing = true;
    for _ in 0..4 {
        desk.read(&open());
    }
    let lines = desk.lines();
    assert!(
        lines.len() == 1 && lines[0].contains("no stop now"),
        "{lines:?}"
    );
}

/// His stop filled first: refused, and pressed again with nothing open.
#[test]
fn a_press_with_proof_that_nothing_is_open_clears_the_line() {
    let mut desk = Desk::new(false);
    desk.finds_nothing = true;
    desk.flatten(true);
    assert!(desk.shown());
    let sold = deal(910, 910, 77, "sell", "out", "client", 2, 124_000);
    desk.read(&Snapshot::new().deal(sold));
    desk.read(&Snapshot::new());
    assert!(desk.venue.position_proven() && desk.shown());
    let events = desk.venue.close(CloseAmount::All);
    assert!(matches!(events[..], [VenueEvent::Rejected(_)]));
    assert!(!desk.shown());
}

/// Accepted, and dropped by the broker: the line says so, and that the stop a
/// refused flatten took off before it may be gone.
#[test]
fn a_close_the_broker_drops_stands_in_the_panel() {
    let mut desk = Desk::new(true);
    desk.finds_nothing = true;
    desk.flatten(true);
    desk.read(&long(2));
    desk.read(&long(2));
    desk.finds_nothing = false;
    let events = desk.venue.close(CloseAmount::All);
    desk.said.extend(events);
    desk.answer();
    assert!(!desk.shown());
    desk.read(&long(2).closed(900, "canceled"));
    let report = desk.venue.reconcile();
    let line = report.unacked().next().unwrap().to_string();
    assert!(line.contains("with 2 unfilled"), "{line}");
    assert!(line.contains("may have no stop now"), "{line}");
}

/// The link drops while a flatten waits for the cancel of the stop. Too old to
/// be sent afterwards, it stands in the panel.
#[test]
fn a_flatten_that_ended_unsent_stands_in_the_panel() {
    let mut desk = Desk::new(true);
    let events = desk.venue.flatten();
    desk.said.extend(events);
    assert!(desk.venue.exit_waits());
    desk.bridge.take_sent();
    desk.bridge.disconnect();
    desk.poll();
    desk.now += 7_000;
    let events = desk.venue.tick(desk.now);
    desk.said.extend(events);
    desk.bridge.connect("bridge-1");
    desk.poll();
    desk.answer();
    desk.read(&long(2));
    assert!(desk.closes.is_empty() && !desk.venue.exit_waits());
    assert!(desk.told(&VenueNotice::ExitDropped) > 0);
    let report = desk.venue.reconcile();
    let line = report.unacked().next().unwrap().to_string();
    assert!(line.contains("may have no stop now"), "{line}");
}
