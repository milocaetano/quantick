//! An exit that was refused, dropped by the broker or ended unsent stands in the
//! Trading panel until the trader presses again or acknowledges it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_trading::reconcile::EXIT_UNSENT;
use quantick_trading::{
    BrokerVenue, CloseAmount, TradeOrigin, TradingVenue, VenueEvent, VenueNotice,
};
use serde_json::json;
use support::{LOGIN, MAGIC, Snapshot, notices, order, position, reply, venue};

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
        let mut desk = Desk::new(false);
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
        assert_eq!(desk.venue.entry_block(), Some(EXIT_UNSENT));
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

/// He presses Close after a refused flatten: the stop it took off is still gone.
#[test]
fn a_close_refused_after_a_refused_flatten_still_says_that_the_stop_may_be_gone() {
    let mut desk = Desk::new(false);
    desk.finds_nothing = true;
    desk.flatten(true);
    let events = desk.venue.close(CloseAmount::All);
    desk.said.extend(events);
    assert!(!desk.shown());
    desk.answer();
    let report = desk.venue.reconcile();
    let line = report.unacked().next().unwrap().to_string();
    assert!(line.contains("may have no stop now"), "{line}");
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
    assert_eq!(desk.told(&VenueNotice::ExitDropped), 1);
    let report = desk.venue.reconcile();
    let line = report.unacked().next().unwrap().to_string();
    assert!(line.contains("may have no stop now"), "{line}");
}
