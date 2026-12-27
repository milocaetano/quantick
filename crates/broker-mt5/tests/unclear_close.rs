//! A close nobody answered may still fill. A flatten pressed by hand over it
//! closes only what it does not cover until it is pressed again, and never
//! more later by itself.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_broker_mt5::machine::{
    CLOSE_PENDING, EXIT_WAITS_MS, PRESS_AFTER_ORDER, STALE_AFTER_MS,
};
use quantick_engine::Side;
use quantick_trading::broker::UNCLEAR_CLOSE;
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, RejectReason, TradeOrigin, TradingVenue, VenueEvent,
    VenueNotice,
};
use serde_json::{Value, json};
use support::{
    LOGIN, MAGIC, Snapshot, account, connected, deal, dec, log_in, notices, order, position, reply,
};

const POSITION: u64 = 77;
const PRICE: i64 = 125_000;

/// The venue over a net account the test fills by hand.
struct Desk {
    venue: Mt5Venue,
    bridge: FakeBridgeHandle,
    net: i64,
    now: i64,
    deals: u64,
    /// The ids of the closes sent, in order.
    closes: Vec<String>,
}

impl Desk {
    fn long(net: i64) -> Self {
        let (venue, bridge) = connected();
        let mut desk = Self {
            venue,
            bridge,
            net,
            now: 0,
            deals: 9_000,
            closes: Vec::new(),
        };
        desk.state(Snapshot::new());
        desk
    }

    /// Push what the account holds with what `beside` adds.
    fn state(&mut self, mut beside: Snapshot) -> Vec<VenueEvent> {
        if self.net != 0 {
            let side = if self.net > 0 { "buy" } else { "sell" };
            let held = position(POSITION, side, self.net.abs(), PRICE, MAGIC);
            beside = beside.position(held);
        }
        self.bridge.push(&beside.line());
        self.venue.poll()
    }

    /// `volume` of the close `id` sells; its deal comes with the next state.
    fn sold(&mut self, id: &str, volume: i64) -> Value {
        let entry = match self.net {
            net if net <= 0 => "in",
            net if net < volume => "inout",
            _ => "out",
        };
        self.net -= volume;
        self.deals += 1;
        let ticket = self.deals;
        let mut line = deal(
            ticket, 501, POSITION, "sell", entry, "expert", volume, PRICE,
        );
        line["comment"] = json!(id);
        line
    }

    fn fill(&mut self, id: &str, volume: i64) -> Vec<VenueEvent> {
        let deal = self.sold(id, volume);
        self.state(Snapshot::new().deal(deal))
    }

    /// The bridge answers what it is asked but the closes.
    fn wait(&mut self, ms: i64) {
        for _ in 0..ms / 1_000 {
            self.now += 1_000;
            self.venue.tick(self.now);
            self.state(Snapshot::new());
            self.note_sent();
        }
    }

    /// The closes that went out since the last look.
    fn note_sent(&mut self) -> usize {
        let before = self.closes.len();
        for line in self.bridge.take_sent() {
            let id = line["id"].as_str().unwrap().to_owned();
            match line["type"].as_str() {
                Some("close") => self.closes.push(id),
                Some("watch") => self.bridge.push(&reply(&id, 10009, "done", 0)),
                _ => {}
            }
        }
        self.closes.len() - before
    }

    fn press(&mut self, again: bool) -> (Vec<VenueEvent>, usize) {
        let beside = if again { self.unclear() } else { Vec::new() };
        let events = self.venue.flatten_by_hand(&TradeOrigin::Trader, &beside);
        (events, self.note_sent())
    }

    /// The first press, its close sent and never answered.
    fn lost(net: i64) -> Self {
        let mut desk = Self::long(net);
        assert_eq!(desk.press(false), (Vec::new(), 1), "one press, no wait");
        desk
    }

    fn unclear(&self) -> Vec<String> {
        self.venue.unclear_closes()
    }
}

fn blocked(sentence: &'static str) -> Vec<VenueEvent> {
    vec![VenueEvent::Rejected(RejectReason::Blocked(sentence))]
}

fn warned() -> (Vec<VenueEvent>, usize) {
    (blocked(UNCLEAR_CLOSE), 0)
}

fn second() -> (Vec<VenueEvent>, usize) {
    (vec![VenueEvent::Notice(VenueNotice::SecondClose)], 1)
}

/// The case of #2534: long 2 ended short 2 with nobody asked.
#[test]
fn a_late_fill_ends_flat_unless_the_hand_pressed_again() {
    for wait in [0, STALE_AFTER_MS + 2_000] {
        let mut desk = Desk::lost(2);
        desk.wait(wait);
        assert_eq!(desk.press(false), warned(), "after {wait} ms");
        desk.wait(3 * STALE_AFTER_MS);
        assert_eq!(desk.closes.len(), 1, "nothing goes out by itself");
        desk.fill("s1-2", 2);
        assert!(desk.venue.position().is_none());
        assert_eq!(desk.unclear(), Vec::<String>::new());
    }
}

#[test]
fn the_second_press_sends_one_close_and_a_turn_is_said() {
    for wait in [0, STALE_AFTER_MS + 2_000] {
        let mut desk = Desk::lost(2);
        desk.wait(wait);
        assert_eq!(desk.press(false), warned());
        assert_eq!(desk.press(true), second(), "after {wait} ms");
        let (first, again) = (desk.closes[0].clone(), desk.closes[1].clone());
        assert_eq!(desk.unclear(), [first.clone(), again.clone()]);

        desk.bridge.push(&reply(&again, 10009, "done", 502));
        desk.fill(&again, 2);
        assert_eq!(desk.unclear(), [first.as_str()], "flat, the first may fill");
        let turned = VenueNotice::CloseTurned {
            side: Side::Sell,
            quantity: dec(2),
        };
        assert_eq!(notices(&desk.fill(&first, 2)), [turned]);
        assert_eq!(desk.note_sent(), 0, "nothing corrects it");
        // Settled: one press closes what the late fill opened.
        assert_eq!(desk.press(false).1, 1);
    }
}

#[test]
fn an_answer_or_an_order_state_settles_the_close() {
    let unknown = json!({
        "type": "reply", "id": "s1-2", "retcode": null, "unknown": true, "error": "not executed",
    });
    // Answered in time, and after it was given up on.
    for wait in [0, STALE_AFTER_MS + 2_000] {
        for answer in [reply("s1-2", 10006, "rejected", 0), unknown.clone()] {
            let mut desk = Desk::lost(2);
            desk.wait(wait);
            assert_eq!(desk.press(false), warned());
            desk.bridge.push(&answer);
            desk.venue.poll();
            assert_eq!(desk.press(false), (Vec::new(), 1), "{wait}: {answer}");
        }
        // Accepted late, then ended by the exchange with nothing filled.
        let mut desk = Desk::lost(2);
        desk.wait(wait);
        desk.bridge.push(&reply("s1-2", 10009, "done", 501));
        desk.venue.poll();
        desk.state(Snapshot::new().closed(501, "canceled"));
        assert_eq!(desk.press(false), (Vec::new(), 1), "{wait}: canceled");
    }
}

/// An unclear answer is no answer.
#[test]
fn a_timeout_or_a_new_bridge_leaves_the_close_unclear() {
    let mut desk = Desk::lost(2);
    desk.bridge.push(&reply("s1-2", 10012, "timeout", 0));
    desk.venue.poll();
    assert_eq!(desk.press(false), warned());
    assert_eq!(desk.press(true), second());

    for bridge in ["bridge-1", "bridge-2"] {
        let mut desk = Desk::lost(2);
        assert_eq!(desk.press(false), warned());
        desk.bridge.disconnect();
        desk.venue.poll();
        desk.bridge.connect(bridge);
        desk.venue.poll();
        desk.state(Snapshot::new());
        desk.note_sent();
        desk.closes.truncate(1);
        assert_eq!(desk.press(false), warned(), "{bridge}");
        assert_eq!(desk.press(true), second(), "{bridge}");
    }
}

/// An order the terminal took is followed as before: a press waits for it, and
/// once nobody knows its end the wait is over, not the close sent.
#[test]
fn an_accepted_close_is_waited_for_until_it_is_lost() {
    let mut desk = Desk::lost(2);
    desk.bridge.push(&reply("s1-2", 10009, "done", 501));
    desk.venue.poll();
    assert_eq!(desk.unclear(), Vec::<String>::new());
    let waits = vec![VenueEvent::Notice(VenueNotice::ExitWaits)];
    assert_eq!(desk.press(false), (waits, 0));
    desk.wait(3 * STALE_AFTER_MS);
    assert_eq!(desk.closes.len(), 1, "the waiting press was dropped");
    assert!(!desk.venue.exit_waits());
    assert_eq!(desk.press(false), warned());
}

/// Listed at work, it is no longer unseen: no press sends beside it.
#[test]
fn a_close_listed_as_working_holds_every_press() {
    let mut desk = Desk::lost(2);
    desk.wait(STALE_AFTER_MS + 2_000);
    let mut line = order(501, "sell", "market", 2, PRICE, MAGIC);
    desk.state(Snapshot::new().order(line.clone()));
    assert_eq!(desk.unclear(), ["s1-2"], "no name, so not known as its own");
    let (events, sent) = desk.press(true);
    assert!(
        matches!(events[..], [VenueEvent::Rejected(_)]),
        "{events:?}"
    );
    assert_eq!(sent, 0);
    line["comment"] = json!("s1-2");
    desk.state(Snapshot::new().order(line));
    assert_eq!(desk.unclear(), Vec::<String>::new());
}

#[test]
fn a_partial_fill_leaves_the_rest_unclear() {
    let mut desk = Desk::lost(2);
    desk.fill("s1-2", 1);
    assert_eq!(desk.press(false), warned());
    let volume = |desk: &mut Desk| {
        desk.venue
            .flatten_by_hand(&TradeOrigin::Trader, &desk.venue.unclear_closes());
        let sent = desk.bridge.take_sent();
        sent.last().map(|line| line["volume"].clone())
    };
    assert_eq!(volume(&mut desk), Some(json!("1")), "what is open, no more");
    // The rest of the first fills: nothing of it is left to wait for.
    desk.fill("s1-2", 1);
    assert_eq!(desk.unclear(), ["s1-3"]);

    // The bridge sent less than was asked, as less was open: filled is over.
    let mut desk = Desk::lost(2);
    desk.state(Snapshot::new().closed(501, "filled"));
    assert_eq!(desk.unclear(), ["s1-2"], "nothing says it is this one");
    let part = desk.sold("s1-2", 1);
    desk.state(Snapshot::new().deal(part).closed(501, "filled"));
    assert_eq!(desk.unclear(), Vec::<String>::new());
}

/// A broker that keeps no comment: one candidate is it, two are nobody's.
#[test]
fn a_deal_without_a_name_settles_only_one_candidate() {
    let mut desk = Desk::lost(2);
    desk.fill("", 2);
    assert_eq!(desk.unclear(), Vec::<String>::new());

    let mut desk = Desk::lost(2);
    desk.press(true);
    desk.fill("", 2);
    assert_eq!(desk.unclear().len(), 2);
    // Its ticket names it after all.
    desk.bridge.push(&reply("s1-3", 10009, "done", 501));
    desk.venue.poll();
    assert_eq!(desk.unclear(), ["s1-2"]);
}

#[test]
fn another_symbol_or_account_has_its_own_closes() {
    let mut desk = Desk::lost(2);
    desk.venue.set_symbol("WDOZ26");
    let mut other = Snapshot::new().position(position(88, "buy", 1, 5_000, MAGIC));
    other.symbol = "WDOZ26".into();
    desk.bridge.push(&other.line());
    desk.venue.poll();
    desk.note_sent();
    assert_eq!(desk.unclear(), Vec::<String>::new());
    assert_eq!(desk.press(false), (Vec::new(), 1), "one press there");
    desk.venue.set_symbol("WINZ26");
    desk.state(Snapshot::new());
    desk.note_sent();
    assert_eq!(desk.press(false), warned(), "still unclear here");

    let mut desk = Desk::lost(2);
    let held = position(POSITION, "buy", 2, PRICE, MAGIC);
    let second = Snapshot::new()
        .account(account(LOGIN + 1, "demo", "exchange"))
        .position(held.clone());
    log_in(&mut desk.venue, &desk.bridge, &second);
    assert_eq!(desk.press(false), (Vec::new(), 1), "one press there");
    log_in(
        &mut desk.venue,
        &desk.bridge,
        &Snapshot::new().position(held),
    );
    assert_eq!(desk.press(false), warned(), "still unclear here");
}

/// What the lock sends is as it was.
#[test]
fn a_flatten_that_is_no_press_never_asks() {
    let mut desk = Desk::lost(2);
    desk.wait(STALE_AFTER_MS + 2_000);
    assert_eq!(desk.venue.flatten(), Vec::new());
    assert_eq!(desk.note_sent(), 1);

    // A hand's flatten beside the lock's waiting one does not take it over.
    let mut desk = Desk::long(2);
    desk.venue.submit(OrderIntent::market(Side::Buy, dec(1)));
    desk.venue.flatten();
    desk.venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    desk.note_sent();
    desk.wait(3 * STALE_AFTER_MS);
    assert_eq!(
        desk.closes.len(),
        2,
        "its rest still goes: {:?}",
        desk.closes
    );
}

/// With nothing lost, a flatten beside a resting target still closes the rest
/// by itself: its own first part, not answered yet, is no unclear close.
#[test]
fn a_flatten_beside_a_target_closes_the_rest() {
    let mut desk = Desk::long(3);
    let target = order(620, "sell", "limit", 1, PRICE + 500, MAGIC);
    desk.state(Snapshot::new().order(target));
    desk.venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    let sent = desk.bridge.take_sent();
    let ids: Vec<_> = (sent.iter())
        .map(|line| line["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(sent[1]["volume"], json!("2"), "{sent:?}");
    desk.bridge.push(&reply(&ids[0], 10009, "done", 620));
    desk.venue.poll();
    desk.bridge.push(&reply(&ids[1], 10009, "done", 501));
    desk.venue.poll();
    let part = desk.sold(&ids[1], 2);
    desk.state(Snapshot::new().deal(part).closed(620, "canceled"));
    desk.wait(3_000);
    assert_eq!(desk.closes.len(), 1, "the last one goes");
    let last = desk.closes[0].clone();
    desk.fill(&last, 1);
    assert!(desk.venue.position().is_none());
    assert_eq!(desk.unclear(), Vec::<String>::new());
}

/// Nor is a turn with nothing lost the hand's to answer again: the flatten it
/// pressed still waits, and closes what the target and the close opened.
#[test]
fn a_waiting_flatten_closes_a_turn_of_answered_closes() {
    let mut desk = Desk::long(2);
    let target = || order(620, "sell", "limit", 2, PRICE + 500, MAGIC);
    desk.state(Snapshot::new().order(target()));
    desk.venue.close(CloseAmount::All);
    desk.note_sent();
    let close = desk.closes[0].clone();
    desk.bridge.push(&reply(&close, 10009, "done", 501));
    desk.venue.poll();
    desk.venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    let cancel = desk.bridge.take_sent();
    let id = cancel[0]["id"].as_str().unwrap();
    desk.bridge.push(&reply(id, 10036, "filled", 0));
    desk.net = 0;
    let hit = deal(
        8_000,
        620,
        POSITION,
        "sell",
        "out",
        "expert",
        2,
        PRICE + 500,
    );
    desk.state(Snapshot::new().deal(hit).closed(620, "filled"));
    let said = notices(&desk.fill(&close, 2));
    assert!(
        matches!(said[..], [VenueNotice::CloseTurned { .. }]),
        "{said:?}"
    );
    desk.wait(2 * STALE_AFTER_MS);
    assert_eq!(desk.closes.len(), 2, "the flatten still closes");
}

/// The second press takes over from the flatten that already waits.
#[test]
fn a_second_press_leaves_nothing_to_go_by_itself() {
    let mut desk = Desk::long(3);
    let target = || Snapshot::new().order(order(620, "sell", "limit", 1, PRICE + 500, MAGIC));
    desk.state(target());
    desk.venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    let cancel = desk.bridge.take_sent();
    desk.closes
        .push(cancel[1]["id"].as_str().unwrap().to_owned());
    let (closing, covered) = (dec(1), dec(2));
    let part = VenueNotice::ClosedBeside { closing, covered };
    let said = vec![VenueEvent::Notice(part)];
    assert_eq!(desk.press(false), (said, 0), "the target's part waits");
    assert_eq!(desk.press(true), second());
    let id = cancel[0]["id"].as_str().unwrap();
    desk.bridge.push(&reply(id, 10009, "done", 620));
    let closes = desk.closes.clone();
    for (ticket, close) in [501, 502].into_iter().zip(&closes) {
        desk.bridge.push(&reply(close, 10009, "done", ticket));
    }
    desk.venue.poll();
    desk.state(Snapshot::new().closed(620, "canceled"));
    for close in &closes {
        let mut part = desk.sold(close, 2);
        part["order"] = json!(if *close == closes[0] { 501 } else { 502 });
        desk.state(Snapshot::new().deal(part));
    }
    assert_eq!(desk.net, -1);
    desk.wait(4 * STALE_AFTER_MS);
    assert_eq!(desk.closes, closes, "nothing corrects it");
}

/// Pressed while flat, a flatten waits; the late fill it waited for drops it.
#[test]
fn a_flatten_pressed_while_flat_never_corrects_the_late_fill() {
    let mut desk = Desk::lost(2);
    desk.press(false);
    desk.press(true);
    let (first, again) = (desk.closes[0].clone(), desk.closes[1].clone());
    desk.fill(&again, 2);
    desk.press(false);
    let said = notices(&desk.fill(&first, 2));
    let turned = |notice: &VenueNotice| matches!(notice, VenueNotice::CloseTurned { .. });
    assert!(said.iter().any(turned), "{said:?}");
    assert!(!desk.venue.exit_waits());
    desk.wait(4 * STALE_AFTER_MS);
    assert_eq!(desk.closes.len(), 2, "nothing corrects it");
}

/// A deal with no name counts for the one close whose order it is of.
#[test]
fn a_deal_of_a_known_order_settles_no_other_close() {
    let mut desk = Desk::lost(2);
    desk.press(true);
    let again = desk.closes[1].clone();
    desk.bridge.push(&reply(&again, 10009, "done", 501));
    desk.venue.poll();
    desk.wait(3 * STALE_AFTER_MS);
    desk.fill("", 2);
    assert_eq!(desk.unclear(), ["s1-2"]);
    let said = notices(&desk.fill("s1-2", 2));
    assert!(
        matches!(said[..], [VenueNotice::CloseTurned { .. }]),
        "{said:?}"
    );
}

/// The second press sends its close even with a target resting: the cancel
/// goes first. Beside a second close on its way, nothing more goes.
#[test]
fn the_second_press_is_not_held_by_a_resting_order() {
    let mut desk = Desk::long(2);
    let target = || Snapshot::new().order(order(620, "sell", "limit", 2, PRICE + 500, MAGIC));
    desk.state(target());
    desk.venue.close(CloseAmount::All);
    desk.bridge.take_sent();
    assert_eq!(desk.press(false), warned());
    desk.venue
        .flatten_by_hand(&TradeOrigin::Trader, &desk.venue.unclear_closes());
    let sent = desk.bridge.take_sent();
    let kinds: Vec<_> = sent.iter().map(|line| line["type"].clone()).collect();
    assert_eq!(kinds, ["cancel", "close"]);
    desk.bridge
        .push(&reply(sent[0]["id"].as_str().unwrap(), 10009, "done", 620));
    desk.bridge
        .push(&reply(sent[1]["id"].as_str().unwrap(), 10009, "done", 700));
    desk.venue.poll();
    assert_eq!(desk.press(false), warned());
    assert_eq!(desk.press(true), (blocked(CLOSE_PENDING), 0));
}

/// Long `net` with a close of `part` sent and never answered.
fn part_lost(net: i64, part: i64) -> Desk {
    let mut desk = Desk::long(net);
    desk.venue.close(CloseAmount::Partial(dec(part)));
    assert_eq!(desk.note_sent(), 1);
    desk
}

/// The one close `desk` sends now, and what it says of the rest.
fn first_press(desk: &mut Desk) -> (i64, i64, String) {
    let events = desk.venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    let sent = desk.bridge.take_sent();
    let closes: Vec<_> = sent.iter().filter(|l| l["type"] == "close").collect();
    let ([close], [VenueNotice::ClosedBeside { closing, covered }]) =
        (&closes[..], &notices(&events)[..])
    else {
        panic!("{sent:?} {events:?}");
    };
    assert_eq!(close["volume"], json!(closing.to_string()));
    let whole = |quantity: &rust_decimal::Decimal| i64::try_from(*quantity).unwrap();
    let id = close["id"].as_str().unwrap().to_owned();
    desk.closes.push(id.clone());
    (whole(closing), whole(covered), id)
}

/// "Close 50%", then Flatten: the free half goes at once, answered or not,
/// and one press never ends short, whichever fills first or never.
#[test]
fn the_first_press_closes_what_no_close_covers() {
    for wait in [0, STALE_AFTER_MS + 2_000] {
        for (order, end) in [([0, 1], 0), ([1, 0], 0)] {
            let mut desk = part_lost(2, 1);
            desk.wait(wait);
            let (closing, covered, _) = first_press(&mut desk);
            assert_eq!((closing, covered), (1, 1), "{wait}");
            let closes = desk.closes.clone();
            for index in order {
                desk.wait(2 * STALE_AFTER_MS);
                desk.fill(&closes[index], 1);
            }
            desk.wait(4 * STALE_AFTER_MS);
            assert_eq!((desk.net, desk.closes.len()), (end, 2));
            assert_eq!(desk.unclear(), Vec::<String>::new());
        }
        // Refused after the free part went out: a hand presses for it.
        let mut desk = part_lost(2, 1);
        desk.wait(wait);
        let (.., free) = first_press(&mut desk);
        let first = desk.closes[0].clone();
        desk.bridge.push(&reply(&first, 10006, "rejected", 0));
        desk.venue.poll();
        desk.bridge.push(&reply(&free, 10009, "done", 502));
        desk.fill(&free, 1);
        desk.wait(4 * STALE_AFTER_MS);
        assert_eq!((desk.net, desk.closes.len()), (1, 2), "never by itself");
        assert_eq!(desk.press(false), (Vec::new(), 1));
    }
}

/// The second press goes beside the close it was warned of, and no other.
#[test]
fn the_second_press_closes_only_the_part_warned_of() {
    let mut desk = part_lost(3, 1);
    let lost = desk.closes.clone();
    assert_eq!(first_press(&mut desk).0, 2);
    let events = desk.venue.flatten_by_hand(&TradeOrigin::Trader, &lost);
    assert_eq!(notices(&events), [VenueNotice::SecondClose]);
    let sent = desk.bridge.take_sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["volume"], json!("1"), "not beside the free part's");
}

#[test]
fn a_partial_fill_or_an_add_leaves_the_exact_free_part() {
    // Three of four closing, one of them filled: two still covered.
    let mut desk = part_lost(4, 3);
    desk.fill("s1-2", 1);
    let (closing, covered, _) = first_press(&mut desk);
    assert_eq!((closing, covered), (1, 2));

    // All covered, then one more bought: the next first press closes that one.
    let mut desk = Desk::lost(2);
    assert_eq!(desk.press(false), warned());
    desk.net = 3;
    desk.deals += 1;
    let add = deal(desk.deals, 900, POSITION, "buy", "in", "client", 1, PRICE);
    desk.state(Snapshot::new().deal(add));
    desk.state(Snapshot::new());
    let (closing, covered, free) = first_press(&mut desk);
    assert_eq!((closing, covered), (1, 2));
    desk.fill("s1-2", 2);
    desk.fill(&free, 1);
    assert_eq!(desk.net, 0);
}

/// Beside an own sell nobody knows the fate of, no part is surely free.
#[test]
fn an_order_in_doubt_leaves_no_part_free() {
    let mut desk = Desk::long(3);
    desk.venue.submit(OrderIntent::market(Side::Sell, dec(1)));
    desk.venue.close(CloseAmount::Partial(dec(1)));
    desk.note_sent();
    desk.wait(2 * STALE_AFTER_MS);
    assert_eq!(desk.press(false), warned());
}

/// A lock's flatten that joins the hand's takes it over whole, as ever.
#[test]
fn another_flatten_that_joins_takes_the_covered_part_too() {
    let mut desk = part_lost(3, 1);
    let target = order(620, "sell", "limit", 1, PRICE + 500, MAGIC);
    desk.state(Snapshot::new().order(target));
    desk.venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    desk.venue.flatten();
    let sent = desk.bridge.take_sent();
    let id = |at: usize| sent[at]["id"].as_str().unwrap().to_owned();
    desk.bridge.push(&reply(&id(0), 10009, "done", 620));
    desk.bridge.push(&reply("s1-2", 10006, "rejected", 0));
    desk.venue.poll();
    let free = desk.sold(&id(1), 1);
    desk.state(Snapshot::new().deal(free).closed(620, "canceled"));
    desk.wait(4 * STALE_AFTER_MS);
    let rest = desk.closes[1].clone();
    desk.fill(&rest, 2);
    assert_eq!(desk.net, 0, "all that was left");
}

/// A position that cannot be read has no part known to be free.
#[test]
fn an_unknown_quantity_only_warns() {
    let mut desk = part_lost(2, 1);
    let mut held = position(POSITION, "buy", 2, PRICE, MAGIC);
    held["volume"] = json!("?");
    desk.bridge.push(&Snapshot::new().position(held).line());
    desk.venue.poll();
    assert!(desk.venue.position_unknown());
    assert_eq!(desk.press(false), warned());
}

/// What a target may still take waits for its cancel, less the covered part.
#[test]
fn the_part_a_target_holds_goes_once_it_is_cancelled() {
    for refused in [false, true] {
        let mut desk = part_lost(3, 1);
        let target = order(620, "sell", "limit", 1, PRICE + 500, MAGIC);
        desk.state(Snapshot::new().order(target));
        desk.venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
        let sent = desk.bridge.take_sent();
        let kinds: Vec<_> = sent.iter().map(|line| line["type"].clone()).collect();
        assert_eq!(kinds, ["cancel", "close"]);
        assert_eq!(sent[1]["volume"], json!("1"));
        let id = |at: usize| sent[at]["id"].as_str().unwrap().to_owned();
        desk.bridge.push(&reply(&id(0), 10009, "done", 620));
        desk.bridge.push(&reply(&id(1), 10009, "done", 501));
        if refused {
            desk.bridge.push(&reply("s1-2", 10006, "rejected", 0));
        }
        desk.venue.poll();
        let free = desk.sold(&id(1), 1);
        desk.state(Snapshot::new().deal(free).closed(620, "canceled"));
        desk.wait(4 * STALE_AFTER_MS);
        assert_eq!(desk.closes.len(), 2, "one more, not the covered one");
        let rest = desk.closes[1].clone();
        desk.fill(&rest, 1);
        if refused {
            assert_eq!(desk.net, 1, "a hand presses again for it");
        } else {
            desk.fill("s1-2", 1);
            assert_eq!(desk.net, 0);
        }
        desk.wait(4 * STALE_AFTER_MS);
        assert_eq!(desk.closes.len(), 2);
    }
}

/// Long `net` with a target of one, a close of one lost, and the first press
/// done: the ids of the cancel and of the free part's close.
fn pressed_beside_a_target(net: i64) -> (Desk, String, String) {
    let mut desk = part_lost(net, 1);
    desk.state(Snapshot::new().order(target()));
    desk.venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    let sent = desk.bridge.take_sent();
    let id = |at: usize| sent[at]["id"].as_str().unwrap().to_owned();
    (desk, id(0), id(1))
}

fn target() -> Value {
    order(620, "sell", "limit", 1, PRICE + 500, MAGIC)
}

/// The position is read before the ended orders: a close that ended in a state
/// may have a fill its position does not show.
#[test]
fn a_close_that_just_ended_still_covers_its_part() {
    for end in ["filled", "canceled", "partial"] {
        let mut desk = part_lost(5, 1);
        desk.venue.close(CloseAmount::Partial(dec(3)));
        desk.note_sent();
        let second = desk.closes[1].clone();
        desk.bridge.push(&reply(&second, 10009, "done", 501));
        desk.fill(&second, 1);
        // One more filled after the position was read.
        desk.state(Snapshot::new().closed(501, end));
        let (closing, ..) = first_press(&mut desk);
        assert_eq!(closing, 1, "{end}: 4 shown, 2 may be gone, 1 covered");
        let part = desk.sold(&second, 1);
        desk.state(Snapshot::new().deal(part));
        let (free, lost) = (desk.closes[2].clone(), desk.closes[0].clone());
        desk.fill(&free, 1);
        desk.fill(&lost, 1);
        desk.wait(4 * STALE_AFTER_MS);
        assert!(desk.net >= 0, "{end}: {}", desk.net);
    }
}

/// Nor does the waiting rest go out on such a state.
#[test]
fn the_waiting_rest_is_sized_by_a_position_read_after_every_end() {
    let (mut desk, cancel, free) = pressed_beside_a_target(3);
    desk.bridge.push(&reply(&cancel, 10009, "done", 620));
    desk.bridge.push(&reply(&free, 10009, "done", 501));
    desk.venue.poll();
    // The free part and the covered one filled after the position was read.
    let covered = desk.closes[0].clone();
    desk.bridge.push(&reply(&covered, 10009, "done", 502));
    desk.venue.poll();
    desk.state(
        Snapshot::new()
            .closed(501, "canceled")
            .closed(502, "canceled"),
    );
    assert_eq!(desk.note_sent(), 0, "not on this position");
    let mut late = desk.sold(&covered, 1);
    late["order"] = json!(502);
    let part = desk.sold(&free, 1);
    desk.state(Snapshot::new().deal(part).deal(late));
    desk.wait(4 * STALE_AFTER_MS);
    let rest = desk.closes[1..].to_vec();
    assert_eq!(rest.len(), 1, "the target's part");
    desk.fill(&rest[0], 1);
    assert_eq!(desk.net, 0);
}

/// An order that may still fill keeps the rest from going out at all.
#[test]
fn the_waiting_rest_never_goes_beside_an_order_that_may_fill() {
    // The cancel refused or never answered, the target still listed.
    for refused in [true, false] {
        let (mut desk, cancel, free) = pressed_beside_a_target(3);
        if refused {
            desk.bridge.push(&reply(&cancel, 10018, "closed", 0));
        }
        desk.bridge.push(&reply(&free, 10009, "done", 501));
        desk.venue.poll();
        let part = desk.sold(&free, 1);
        desk.state(Snapshot::new().deal(part).order(target()));
        for _ in 0..4 * STALE_AFTER_MS / 1_000 {
            desk.now += 1_000;
            desk.venue.tick(desk.now);
            desk.state(Snapshot::new().order(target()));
            desk.note_sent();
        }
        assert_eq!(desk.closes.len(), 1, "refused {refused}");
        assert!(!desk.venue.exit_waits(), "dropped, and said");
    }
    // A sell of its own whose answer never came.
    let mut desk = part_lost(3, 1);
    desk.venue.submit(OrderIntent::market(Side::Sell, dec(1)));
    assert_eq!(desk.press(false).1, 1);
    desk.wait(4 * STALE_AFTER_MS);
    assert_eq!(desk.closes.len(), 2, "nothing more by itself");
}

/// A cancelled target may have filled in part: until the position is read
/// again, a press leaves that part out.
#[test]
fn a_target_just_cancelled_still_covers_its_part() {
    let (mut desk, cancel, _) = pressed_beside_a_target(4);
    desk.bridge.push(&reply(&cancel, 10009, "done", 620));
    desk.venue.poll();
    let events = desk.venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    assert_eq!(desk.note_sent(), 0, "{events:?}");
}

/// A flatten of a size not read covers whatever turns out to be open, on
/// either side.
#[test]
fn a_close_of_all_of_it_covers_either_side() {
    let (venue, bridge) = connected();
    let mut desk = Desk {
        venue,
        bridge,
        net: 0,
        now: 0,
        deals: 9_000,
        closes: Vec::new(),
    };
    let mut held = position(POSITION, "sell", 2, PRICE, MAGIC);
    held["volume"] = json!("?");
    desk.state(Snapshot::new().position(held));
    assert_eq!(desk.press(false).1, 1);
    desk.net = -2;
    desk.state(Snapshot::new());
    assert!(desk.venue.position().is_some());
    assert_eq!(desk.press(false), warned());
}

/// A close that ended with nothing filled was said to have: its part waits
/// for a hand, not for the app.
#[test]
fn the_part_of_a_close_that_ended_is_never_sent_again_by_itself() {
    let mut desk = part_lost(4, 1);
    desk.venue.close(CloseAmount::Partial(dec(2)));
    desk.note_sent();
    let second = desk.closes[1].clone();
    desk.bridge.push(&reply(&second, 10009, "done", 501));
    desk.venue.poll();
    desk.state(Snapshot::new().closed(501, "canceled"));
    let (closing, covered, _) = first_press(&mut desk);
    assert_eq!((closing, covered), (1, 1));
    desk.wait(4 * STALE_AFTER_MS);
    assert_eq!(desk.closes.len(), 3, "nothing more by itself");
}

/// After a log-in the deals are read again. Until then the position shown may
/// be from before a fill whose close is settled.
#[test]
fn a_press_while_the_deals_are_read_again_only_warns() {
    let mut desk = part_lost(5, 1);
    desk.venue.close(CloseAmount::Partial(dec(3)));
    desk.note_sent();
    let second = desk.closes[1].clone();
    desk.venue.tick(100);
    let out = Snapshot::new().account(Value::Null);
    desk.bridge.push(&out.line());
    desk.venue.poll();
    desk.bridge.take_sent();
    // The position from before the fill, the deal after it.
    let held = position(POSITION, "buy", 5, PRICE, MAGIC);
    let filled = desk.sold(&second, 3);
    let half_read = Snapshot::new().position(held).deal(filled);
    desk.bridge.push(&half_read.line());
    desk.venue.poll();
    let watches = desk.bridge.take_sent();
    desk.venue.tick(100 + EXIT_WAITS_MS);
    assert_eq!(desk.unclear(), [desk.closes[0].clone()]);
    assert_eq!(desk.press(false), warned());
    for id in support::ids(&watches) {
        desk.bridge.push(&reply(&id, 10009, "done", 0));
    }
    desk.venue.poll();
    assert_eq!(desk.press(false), warned(), "answered, not read yet");
    desk.state(Snapshot::new());
    let (closing, covered, _) = first_press(&mut desk);
    assert_eq!((closing, covered), (1, 1), "of the 2 left");
}

/// A broker that keeps no comment: whose fill it was is a guess, and no part
/// is sized by one.
#[test]
fn a_guessed_fill_leaves_no_part_free() {
    let mut desk = part_lost(5, 2);
    desk.fill("", 1);
    assert_eq!(desk.unclear().len(), 1, "one of 2 is left");
    assert_eq!(desk.press(false), warned());
    assert_eq!(desk.press(true), second());

    // Nor once that close is settled: the guess may have been wrong.
    let mut desk = part_lost(5, 1);
    desk.fill("", 1);
    assert_eq!(desk.unclear(), Vec::<String>::new());
    desk.venue.close(CloseAmount::Partial(dec(1)));
    desk.note_sent();
    assert_eq!(desk.press(false), warned());

    // The deal came before the answer that gives its order.
    let mut desk = part_lost(5, 2);
    desk.venue.close(CloseAmount::Partial(dec(2)));
    desk.note_sent();
    desk.fill("", 1);
    let first = desk.closes[0].clone();
    desk.bridge.push(&reply(&first, 10009, "done", 501));
    desk.venue.poll();
    assert_eq!(desk.press(false), warned());
}

/// A Close pressed while the hand's flatten waits leaves it the hand's: the
/// covered part is not sent by the app. Nor when the Close came first.
#[test]
fn a_close_pressed_beside_a_waiting_flatten_sends_no_covered_part() {
    for close_first in [false, true] {
        let mut desk = part_lost(3, 1);
        let resting = desk.closes[0].clone();
        desk.bridge.push(&reply(&resting, 10009, "done", 501));
        desk.venue.poll();
        let listed = || order(501, "sell", "market", 1, PRICE, MAGIC);
        if close_first {
            desk.venue.submit(OrderIntent::market(Side::Buy, dec(1)));
            desk.venue.close(CloseAmount::All);
        } else {
            desk.press(false);
            desk.venue.close(CloseAmount::Partial(dec(1)));
        }
        desk.note_sent();
        assert_eq!(desk.closes.len(), 2, "the free part went out");
        for _ in 0..7 {
            desk.now += 1_000;
            desk.venue.tick(desk.now);
            desk.state(Snapshot::new().order(listed()));
            desk.note_sent();
        }
        desk.press(false);
        let sent = desk.closes.len();
        let part = desk.sold(&resting, 1);
        desk.state(Snapshot::new().deal(part));
        desk.wait(4 * STALE_AFTER_MS);
        assert_eq!(desk.closes.len(), sent, "close first: {close_first}");
        let late = desk.closes[1].clone();
        desk.fill(&late, 2);
        assert_eq!(desk.net, 0);
    }
}

/// Accepted without a ticket and listed under its name, a close is counted
/// once: the free part goes at once.
#[test]
fn a_close_listed_with_no_ticket_answered_is_counted_once() {
    let mut desk = part_lost(6, 3);
    let first = desk.closes[0].clone();
    desk.bridge.push(&reply(&first, 10009, "done", 0));
    desk.venue.poll();
    desk.venue.close(CloseAmount::Partial(dec(2)));
    desk.note_sent();
    let mut line = order(501, "sell", "market", 3, PRICE, MAGIC);
    line["comment"] = json!(first);
    for _ in 0..2 {
        desk.state(Snapshot::new().order(line.clone()));
    }
    let (closing, covered, _) = first_press(&mut desk);
    assert_eq!((closing, covered), (1, 2));
}

/// A nameless fill that may be of two closes is nobody's: the rest that waits
/// is dropped, and that is said.
#[test]
fn a_fill_that_is_nobodys_never_ends_the_wait_unsaid() {
    let mut desk = part_lost(4, 1);
    let first = desk.closes[0].clone();
    desk.bridge.push(&reply(&first, 10009, "done", 0));
    desk.venue.poll();
    desk.venue.close(CloseAmount::Partial(dec(2)));
    desk.note_sent();
    let second = desk.closes[1].clone();
    desk.bridge.push(&reply(&second, 10012, "timeout", 0));
    desk.venue.poll();
    desk.state(Snapshot::new().order(order(501, "sell", "market", 1, PRICE, MAGIC)));
    let (events, sent) = desk.press(false);
    let part = VenueNotice::ClosedBeside {
        closing: dec(1),
        covered: dec(2),
    };
    assert_eq!((notices(&events), sent), (vec![part], 0));
    let mut said = notices(&desk.fill("", 1));
    for _ in 0..4 * STALE_AFTER_MS / 1_000 {
        desk.now += 1_000;
        said.extend(notices(&desk.venue.tick(desk.now)));
        said.extend(notices(&desk.state(Snapshot::new())));
        desk.note_sent();
    }
    assert_eq!(desk.closes.len(), 2);
    assert!(said.contains(&VenueNotice::ExitDropped), "{said:?}");
}

const WARNING: &str = "the warning of the button";

/// The buttons that send nothing at a first press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Button {
    Close,
    Half,
    Reverse,
}
const BUTTONS: [Button; 3] = [Button::Close, Button::Half, Button::Reverse];

impl Desk {
    /// One press, and what it sent: the kind and volume of each line.
    fn button(&mut self, button: Button, again: bool) -> (Vec<VenueEvent>, Vec<(String, i64)>) {
        let beside = if again { self.unclear() } else { Vec::new() };
        // The position was there before this session: an entry wants the ack.
        let revision = self.venue.reconcile().revision;
        let _ = self.venue.ack_reconcile(revision);
        let turn = OrderIntent::market(Side::Sell, dec(2 * self.net.abs()));
        let events = match button {
            Button::Close => {
                (self.venue).close_by_hand(&TradeOrigin::Trader, CloseAmount::All, &beside, WARNING)
            }
            Button::Half => {
                let half = CloseAmount::Partial(dec(1));
                self.venue
                    .close_by_hand(&TradeOrigin::Trader, half, &beside, WARNING)
            }
            Button::Reverse => self.venue.reverse_by_hand(turn, &beside, WARNING),
        };
        let mut sent = Vec::new();
        for line in self.bridge.take_sent() {
            let id = line["id"].as_str().unwrap().to_owned();
            let kind = line["type"].as_str().unwrap().to_owned();
            if kind == "close" {
                self.closes.push(id);
            }
            if let Some(volume) = line["volume"].as_str() {
                sent.push((kind, volume.parse().unwrap()));
            }
        }
        (events, sent)
    }

    /// Answers the first close with `line`.
    fn told(&mut self, line: &Value) {
        self.bridge.push(line);
        self.venue.poll();
    }
}

/// What `button` sends of a position of `held`.
fn sends(button: Button, held: i64) -> Vec<(String, i64)> {
    vec![match button {
        Button::Close => ("close".to_owned(), held),
        Button::Half => ("close".to_owned(), 1),
        Button::Reverse => ("submit".to_owned(), 2 * held),
    }]
}

/// The first close of 2 of 2, by what became of it: does a press ask first,
/// and what is held then.
#[test]
fn only_a_close_with_no_answer_asks_and_the_next_press_sends() {
    type Fate = fn(&mut Desk);
    let cases: [(&str, bool, i64, Fate); 9] = [
        ("just sent", true, 2, |_| {}),
        ("late", true, 2, |desk| desk.wait(STALE_AFTER_MS + 2_000)),
        ("refused", false, 2, |desk| {
            desk.told(&reply("s1-2", 10006, "rejected", 0));
        }),
        ("refused late", false, 2, |desk| {
            desk.wait(STALE_AFTER_MS + 2_000);
            desk.told(&reply("s1-2", 10006, "rejected", 0));
        }),
        ("a timeout", true, 2, |desk| {
            desk.told(&reply("s1-2", 10012, "timeout", 0));
        }),
        ("accepted, then lost", true, 2, |desk| {
            desk.told(&reply("s1-2", 10009, "done", 501));
            desk.wait(3 * STALE_AFTER_MS);
        }),
        ("accepted without ticket, then lost", true, 2, |desk| {
            desk.told(&reply("s1-2", 10009, "done", 0));
            desk.wait(3 * STALE_AFTER_MS);
        }),
        ("partly filled", true, 1, |desk| drop(desk.fill("s1-2", 1))),
        ("partly filled, then ended", false, 1, |desk| {
            desk.told(&reply("s1-2", 10009, "done", 501));
            desk.fill("s1-2", 1);
            desk.state(Snapshot::new().closed(501, "canceled"));
            desk.state(Snapshot::new());
        }),
    ];
    for (fate, asks, held, happens) in cases {
        for button in BUTTONS {
            let name = format!("{fate}, {button:?}");
            let mut desk = Desk::lost(2);
            happens(&mut desk);
            assert_eq!(desk.net, held, "{name}");
            if asks {
                assert_eq!(
                    desk.button(button, false),
                    (blocked(WARNING), vec![]),
                    "{name}"
                );
                assert_eq!(desk.button(button, true).1, sends(button, held), "{name}");
            } else {
                assert_eq!(desk.button(button, false).1, sends(button, held), "{name}");
            }
            let sent = desk.closes.len();
            desk.wait(4 * STALE_AFTER_MS);
            assert_eq!(desk.closes.len(), sent, "{name}: nothing goes by itself");
        }
    }
    // Filled, late or not: nothing is open.
    for wait in [0, STALE_AFTER_MS + 2_000] {
        let mut desk = Desk::lost(2);
        desk.wait(wait);
        desk.button(Button::Close, false);
        desk.fill("s1-2", 2);
        let flat = vec![VenueEvent::Rejected(RejectReason::NoPosition)];
        assert_eq!(desk.button(Button::Close, false), (flat, vec![]));
    }
}

/// No warning where the next press would send nothing: the answer says why.
#[test]
fn a_press_that_would_send_nothing_does_not_ask_for_another() {
    // A second close the broker works on covers all of it.
    let mut desk = Desk::lost(2);
    desk.button(Button::Close, true);
    let again = desk.closes[1].clone();
    desk.told(&reply(&again, 10009, "done", 502));
    for press in [false, true] {
        let pending = (blocked(CLOSE_PENDING), vec![]);
        assert_eq!(desk.button(Button::Close, press), pending);
    }
    // An own sell on its way may take all of it.
    let mut desk = Desk::lost(2);
    desk.venue.submit(OrderIntent::market(Side::Sell, dec(2)));
    desk.note_sent();
    for press in [false, true] {
        let crosses = (blocked(PRESS_AFTER_ORDER), vec![]);
        assert_eq!(desk.button(Button::Close, press), crosses);
        assert_eq!(desk.button(Button::Half, press), crosses);
    }
    // One that takes a part leaves the rest to the second press.
    let mut desk = Desk::lost(2);
    desk.venue.submit(OrderIntent::market(Side::Sell, dec(1)));
    desk.note_sent();
    assert_eq!(desk.button(Button::Close, false).0, blocked(WARNING));
    let (_, sent) = desk.button(Button::Close, true);
    assert_eq!(sent, [("close".to_owned(), 1)]);
    // What the venue refuses anyway is said, not asked about.
    let mut desk = Desk::lost(2);
    desk.venue.halt();
    desk.bridge.take_sent();
    let halted = vec![VenueEvent::Rejected(RejectReason::KillHalted)];
    assert_eq!(desk.button(Button::Reverse, false), (halted, vec![]));
}

fn agent() -> TradeOrigin {
    TradeOrigin::Agent("mcp".to_owned())
}

fn close(venue: &mut Mt5Venue, hand: &TradeOrigin, amount: CloseAmount) -> Vec<VenueEvent> {
    let events = venue.close_by_hand(hand, amount, &[], WARNING);
    assert_eq!(events, blocked(WARNING));
    events
}

/// Nothing of a waiting exit goes out by itself once a Close was told that
/// nothing was sent; without that press, or with an agent's, the rest of the
/// trader's flatten goes.
#[test]
fn a_warned_press_holds_the_flatten_that_waited() {
    type Press = fn(&mut Mt5Venue) -> Vec<VenueEvent>;
    let presses: [(bool, Option<Press>); 5] = [
        (false, None),
        (
            true,
            Some(|venue| close(venue, &TradeOrigin::Trader, CloseAmount::All)),
        ),
        (
            false,
            Some(|venue| close(venue, &agent(), CloseAmount::All)),
        ),
        (
            false,
            Some(|venue| close(venue, &agent(), CloseAmount::Partial(dec(1)))),
        ),
        (false, Some(|venue| venue.flatten_by_hand(&agent(), &[]))),
    ];
    for (held, press) in presses {
        let mut desk = part_lost(3, 1);
        desk.venue.submit(OrderIntent::market(Side::Sell, dec(1)));
        let sell = desk.bridge.take_sent()[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(desk.press(false).1, 1, "the sell's part waits");
        let free = desk.closes[1].clone();
        if let Some(press) = press {
            press(&mut desk.venue);
            assert_eq!(desk.note_sent(), 0, "nothing goes out");
        }
        desk.told(&reply(&sell, 10006, "rejected", 0));
        desk.told(&reply(&free, 10009, "done", 502));
        let mut said = notices(&desk.fill(&free, 1));
        for _ in 0..12 {
            desk.now += 1_000;
            said.extend(notices(&desk.venue.tick(desk.now)));
            said.extend(notices(&desk.state(Snapshot::new())));
            desk.note_sent();
        }
        assert_eq!(desk.closes.len(), if held { 2 } else { 3 });
        let dropped = |said: &VenueNotice| matches!(said, VenueNotice::ExitCut { .. });
        assert_eq!(said.iter().any(dropped), held, "{said:?}");
    }
}

/// One Close beside an order on its way, its first part lost: the app does not
/// send the same close again by itself.
#[test]
fn a_waiting_close_never_goes_over_one_that_got_lost() {
    let mut desk = Desk::long(2);
    desk.venue.submit(OrderIntent::market(Side::Buy, dec(1)));
    let buy = desk.bridge.take_sent()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(desk.button(Button::Close, false).1, sends(Button::Close, 2));
    desk.told(&reply(&buy, 10006, "rejected", 0));
    desk.wait(4 * STALE_AFTER_MS);
    assert_eq!(desk.closes.len(), 1);
    assert!(!desk.venue.exit_waits());
    assert_eq!(desk.button(Button::Close, false).0, blocked(WARNING));
    assert_eq!(desk.button(Button::Close, true).1, sends(Button::Close, 2));
}

/// Another hand's flatten changes nothing of an exit that waits: all of it
/// goes once the closes before it are refused.
#[test]
fn an_agents_flatten_leaves_the_rest_of_an_exit_whole() {
    let other = TradeOrigin::Agent("other".to_owned());
    for first in [TradeOrigin::Trader, other] {
        for asks in [false, true] {
            let mut desk = Desk::long(3);
            desk.venue.submit(OrderIntent::market(Side::Sell, dec(1)));
            let sell = desk.bridge.take_sent()[0]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            desk.venue.flatten_by_hand(&first, &[]);
            assert_eq!(desk.note_sent(), 1, "the sell's part waits");
            if asks {
                desk.venue.flatten_by_hand(&agent(), &[]);
                close(&mut desk.venue, &agent(), CloseAmount::All);
                assert_eq!(desk.note_sent(), 0, "nothing goes out");
            }
            let part = desk.closes[0].clone();
            desk.told(&reply(&sell, 10006, "rejected", 0));
            desk.told(&reply(&part, 10006, "rejected", 0));
            desk.state(Snapshot::new());
            desk.state(Snapshot::new());
            let sent = desk.bridge.take_sent();
            let closes: Vec<_> = (sent.iter())
                .filter(|line| line["type"] == "close")
                .map(|line| line["volume"].as_str().unwrap())
                .collect();
            assert_eq!(closes, ["3"], "{first:?}, asked: {asks}");
        }
    }
}

/// The warning said that nothing was sent: a Reverse that went says so.
#[test]
fn a_reverse_sent_over_an_unclear_close_says_it() {
    let mut desk = Desk::lost(2);
    let (events, _) = desk.button(Button::Reverse, true);
    assert_eq!(notices(&events), [VenueNotice::ReversedBeside]);
    let mut desk = Desk::long(2);
    assert_eq!(notices(&desk.button(Button::Reverse, false).0), []);
}

/// Reverse waits for anything on its way but an unclear close.
#[test]
fn only_an_unclear_close_is_no_other_in_flight() {
    let mut desk = Desk::lost(2);
    assert_eq!(
        (desk.venue.in_flight(), desk.venue.others_in_flight()),
        (1, 0)
    );
    desk.venue.submit(OrderIntent::market(Side::Buy, dec(1)));
    assert_eq!(desk.venue.others_in_flight(), 1);
    let mut desk = Desk::lost(2);
    desk.told(&reply("s1-2", 10009, "done", 501));
    assert_eq!(desk.venue.others_in_flight(), 1, "accepted: it is answered");
}
