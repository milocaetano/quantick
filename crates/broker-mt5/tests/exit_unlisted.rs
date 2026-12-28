//! #2776: an exit does not end because the terminal lists no position. It ends
//! once the deals show that the position closed, or goes out once that position
//! is listed again, for no more than was open at the press.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_broker_mt5::machine::{EXIT_WAITS, EXIT_WAITS_MS};
use quantick_engine::Side;
use quantick_trading::reconcile::UNRECONCILED;
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, TradeOrigin, TradingVenue, VenueEvent, VenueNotice,
};
use serde_json::{Value, json};
use support::{MAGIC, Snapshot, connected, deal, dec, ids, notices, order, position, reply, venue};

/// What a flatten says while its position is not listed.
const UNLISTED: VenueNotice = VenueNotice::ExitUnlisted { cancels: true };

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

fn holding(ticket: u64, net: i64) -> Snapshot {
    let side = if net > 0 { "buy" } else { "sell" };
    match net {
        0 => Snapshot::new(),
        _ => Snapshot::new().position(position(ticket, side, net.abs(), 124_000, MAGIC)),
    }
}

fn long(net: i64) -> Snapshot {
    holding(77, net)
}

fn sold(ticket: u64, quantity: i64) -> Value {
    deal(ticket, ticket, 77, "sell", "out", "sl", quantity, 124_050)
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
        Self::of(venue, bridge)
    }

    fn of(venue: Mt5Venue, bridge: FakeBridgeHandle) -> Self {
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

    /// The Trading panel shows the wait, to be acknowledged.
    fn shown(&self) -> bool {
        self.venue.reconcile().unacked().any(|m| m.is_exit())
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

/// The lock's flatten is the one that no hand pressed.
#[test]
fn a_flatten_waits_for_its_position_and_closes_it_once_listed() {
    for by_hand in [false, true] {
        let mut desk = Desk::new(true);
        desk.flatten(by_hand);
        for read in 1..=6 {
            desk.read(&long(0));
            assert!(desk.closes.is_empty(), "read {read}");
            assert!(desk.venue.exit_waits(), "read {read}");
            assert_eq!(desk.told(&UNLISTED), usize::from(read >= 3), "read {read}");
            assert_eq!(desk.shown(), read >= 3, "read {read}");
        }
        desk.read(&long(2));
        assert_eq!(desk.closed(), [(77, "2")], "by hand {by_hand}");
        assert!(!desk.venue.exit_waits());
        assert!(!desk.shown());
    }
}

#[test]
fn the_wait_ends_with_the_deals_that_closed_the_position() {
    for wrong in 0..5 {
        let mut desk = Desk::new(true);
        desk.flatten(true);
        for _ in 0..wrong {
            desk.read(&long(0));
        }
        desk.read(&long(0).deal(sold(910, 2)));
        desk.read(&long(0));
        assert!(!desk.venue.exit_waits(), "after {wrong}");
        assert!(desk.closes.is_empty() && !desk.refused(), "after {wrong}");
        assert_eq!(desk.venue.entry_block(), None, "after {wrong}");
        assert_eq!(desk.told(&VenueNotice::ExitDropped), 0, "after {wrong}");
    }
}

#[test]
fn never_more_is_closed_than_was_open_nor_another_position() {
    let bought = deal(911, 911, 77, "buy", "in", "client", 1, 124_000);
    let part = long(0).deal(sold(910, 1));
    let none: &[(u64, &str)] = &[];
    let cases = [
        ("added to", long(0).deal(bought), long(3), &[(77, "2")][..]),
        ("closed in part", part, long(1), &[(77, "1")][..]),
        ("less is listed", long(0), long(1), &[(77, "1")][..]),
        ("another ticket", long(0), holding(88, 2), none),
        ("the other side", long(0), long(-2), none),
    ];
    for (name, missing, back, closed) in cases {
        let mut desk = Desk::new(true);
        desk.flatten(true);
        desk.read(&long(0));
        desk.read(&missing);
        for _ in 0..3 {
            desk.read(&long(0));
        }
        desk.read(&back);
        desk.read(&back);
        assert_eq!(desk.closed(), closed, "{name}");
        let dropped = desk.told(&VenueNotice::ExitDropped);
        assert_eq!(dropped, usize::from(closed.is_empty()), "{name}");
    }
}

/// The list showed that 1 of 2 was taken off before its deal came: that deal
/// takes nothing from what the flatten is still to close.
#[test]
fn a_deal_the_list_was_ahead_of_leaves_the_flatten_what_is_open() {
    for refused in [false, true] {
        let mut desk = Desk::new(!refused);
        desk.read(&long(1));
        desk.finds_nothing = refused;
        desk.flatten(true);
        if !refused {
            desk.read(&long(0));
        }
        desk.finds_nothing = false;
        desk.closes.clear();
        for _ in 0..2 {
            desk.read(&long(0).deal(sold(910, 1)));
            assert!(desk.venue.exit_waits(), "refused {refused}");
        }
        desk.read(&long(1));
        desk.read(&long(1));
        assert_eq!(desk.closed(), [(77, "1")], "refused {refused}");
    }
}

/// The first list of the session was wrong, so no deal proves anything: the deal
/// of a real close ends the wait all the same.
#[test]
fn after_a_wrong_first_list_a_real_close_leaves_no_flatten_waiting() {
    let opened = deal(900, 77, 77, "buy", "in", "expert", 2, 124_000);
    for lists_behind in 0..3 {
        let (mut venue, bridge) = venue();
        bridge.connect("bridge-1");
        bridge.push(&long(0).deal(opened.clone()).line());
        venue.poll();
        venue.tick(0);
        bridge.take_sent();
        let mut desk = Desk::of(venue, bridge);
        desk.read(&long(2));
        let mut state = if lists_behind > 0 { long(2) } else { long(0) };
        state = state.deal(sold(910, 2));
        desk.read(&state);
        for _ in 1..lists_behind {
            desk.read(&long(2));
        }
        desk.read(&long(0));
        desk.flatten(true);
        for _ in 0..4 {
            desk.read(&long(0));
        }
        assert!(!desk.venue.exit_waits(), "{lists_behind} behind");
        assert_eq!(desk.told(&UNLISTED), 0, "{lists_behind} behind");
    }
}

/// A Close waits for an order on its way, which takes the position off. One
/// opened at the terminal since is not its own, listed or not.
#[test]
fn a_waiting_close_takes_no_position_opened_later() {
    let mut desk = Desk::new(false);
    let sell = OrderIntent::market(Side::Sell, dec(2));
    let events = desk.venue.submit(sell);
    desk.said.extend(events);
    let asked = desk.bridge.take_sent();
    let id = asked[0]["id"].as_str().unwrap();
    desk.bridge.push(&reply(id, 10009, "done", 900));
    desk.poll();
    let events = desk.venue.close(CloseAmount::All);
    desk.said.extend(events);
    desk.answer();
    assert!(desk.venue.exit_waits() && desk.closes.is_empty());
    let sold = deal(910, 900, 77, "sell", "out", "expert", 2, 124_000);
    let bought = deal(911, 88, 88, "buy", "in", "client", 2, 124_000);
    desk.read(&long(0).deal(sold).deal(bought).closed(900, "filled"));
    desk.read(&long(0));
    desk.read(&holding(88, 2));
    desk.read(&holding(88, 2));
    assert!(desk.closes.is_empty(), "{:?}", desk.closed());
    assert!(!desk.venue.exit_waits());
    assert_eq!(desk.told(&VenueNotice::ExitDropped), 1);
}

/// The bridge found no position, as it turned meanwhile. Pressed again before
/// the next read, the flatten is still for the one he saw.
#[test]
fn a_second_press_after_a_refused_close_takes_no_other_position() {
    for by_hand in [true, false] {
        let mut desk = Desk::new(false);
        desk.finds_nothing = true;
        desk.flatten(by_hand);
        desk.flatten(by_hand);
        desk.finds_nothing = false;
        desk.closes.clear();
        desk.read(&holding(88, -1).deal(deal(910, 88, 77, "sell", "inout", "client", 3, 124_000)));
        desk.read(&holding(88, -1));
        assert!(desk.closes.is_empty(), "{:?}", desk.closed());
        assert!(!desk.venue.exit_waits());
        assert_eq!(desk.told(&VenueNotice::ExitDropped), 1);
    }
}

/// 2 were open at the press; 1 was added since and 1 taken off. Only what is
/// left of the 2 goes, and that the rest stays is said.
#[test]
fn a_flatten_that_leaves_what_was_added_says_so() {
    let mut desk = Desk::new(false);
    desk.finds_nothing = true;
    desk.flatten(true);
    desk.finds_nothing = false;
    desk.closes.clear();
    let bought = deal(911, 911, 77, "buy", "in", "client", 1, 124_000);
    desk.read(&long(2).deal(bought).deal(sold(912, 1)));
    desk.read(&long(2));
    assert_eq!(desk.closed(), [(77, "1")]);
    assert_eq!(desk.told(&VenueNotice::ExitCut { sent: dec(1) }), 1);
}

/// What was open at the press is taken off, but he added to it meanwhile: the
/// rest is not closed, and that is said.
#[test]
fn a_flatten_whose_part_is_off_while_more_is_open_is_dropped_aloud() {
    let mut desk = Desk::new(true);
    desk.flatten(true);
    desk.read(&long(0));
    let bought = deal(911, 911, 77, "buy", "in", "client", 1, 124_000);
    desk.read(&long(0).deal(bought).deal(sold(912, 2)));
    desk.read(&long(0));
    desk.read(&long(1));
    assert!(desk.closes.is_empty() && !desk.venue.exit_waits());
    assert_eq!(desk.told(&VenueNotice::ExitDropped), 1);
}

/// An order whose answer named no ticket is known once it is listed. Filled and
/// stopped out between two reads, its deals show the whole of it, though the
/// list is behind them; not so if a part of it was history already.
#[test]
fn a_position_opened_and_closed_between_two_reads_holds_no_flatten_back() {
    let filled = |ticket, part| deal(ticket, 601, 601, "sell", "in", "expert", part, 124_000);
    for history in [false, true] {
        let (mut venue, bridge) = venue();
        bridge.connect("bridge-1");
        let first = if history {
            Snapshot::new().deal(filled(801, 1))
        } else {
            Snapshot::new()
        };
        bridge.push(&first.line());
        venue.poll();
        venue.tick(0);
        bridge.take_sent();
        let mut desk = Desk::of(venue, bridge);
        desk.read(&long(0).order(order(601, "sell", "limit", 2, 124_000, MAGIC)));
        let behind = holding(601, if history { 0 } else { -2 });
        let stopped = deal(803, 602, 601, "buy", "out", "sl", 2, 124_050);
        desk.read(&behind.deal(filled(802, 2)).deal(stopped));
        desk.read(&long(0));
        assert_eq!(desk.venue.position_proven(), !history);
        desk.flatten(true);
        assert!(!desk.venue.exit_waits(), "history {history}");
    }
}

/// Nothing is listed already as he presses: he is told at once, each time.
#[test]
fn pressed_while_nothing_is_listed_it_waits_too() {
    let mut desk = Desk::new(false);
    desk.read(&long(0));
    for press in 1..=3 {
        desk.flatten(true);
        assert_eq!(desk.told(&UNLISTED), press);
        assert!(!desk.refused());
        desk.read(&long(0));
    }
    desk.read(&long(2));
    assert_eq!(desk.closed(), [(77, "2")]);
}

/// The list was right when the close went out, and wrong as the bridge looked.
#[test]
fn a_close_the_bridge_found_no_position_for_goes_out_again() {
    for (stop, really_closed) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut desk = Desk::new(stop);
        desk.finds_nothing = true;
        desk.flatten(true);
        if stop {
            desk.read(&long(2));
        }
        assert_eq!(desk.closed(), [(77, "2")]);
        assert!(desk.venue.exit_waits() && !desk.refused());
        desk.finds_nothing = false;
        if really_closed {
            desk.read(&long(0).deal(sold(910, 2)));
            desk.read(&long(0));
            assert!(!desk.venue.exit_waits());
            assert_eq!(desk.closes.len(), 1);
        } else {
            desk.read(&long(0));
            desk.read(&long(3));
            assert_eq!(desk.closed(), [(77, "2"), (77, "2")]);
        }
    }
}

/// Said to be closed while it is listed, time after time: not asked without end.
#[test]
fn a_listed_position_the_bridge_never_finds_ends_in_a_refusal() {
    let mut desk = Desk::new(false);
    desk.finds_nothing = true;
    desk.flatten(true);
    for _ in 0..4 {
        desk.read(&long(2));
    }
    assert_eq!(desk.closes.len(), 3);
    assert!(desk.refused() && !desk.venue.exit_waits());
    assert_eq!(desk.told(&UNLISTED), 0);
}

/// Told, he buys before the next read: that is not what he pressed for.
#[test]
fn a_position_opened_after_the_press_is_left_alone() {
    for (ticket, net, closed) in [(950, 1, None), (77, 3, Some((77, "2")))] {
        let mut desk = Desk::new(false);
        for _ in 0..4 {
            desk.read(&long(0));
        }
        let revision = desk.venue.reconcile().revision;
        desk.venue.ack_reconcile(revision).unwrap();
        desk.flatten(true);
        assert_eq!(desk.told(&UNLISTED), 1);
        let _ = (desk.venue).submit(OrderIntent::market(Side::Buy, dec(1)));
        let sent = desk.bridge.take_sent();
        assert_eq!(sent[0]["type"], "submit", "{sent:?}");
        let id = sent[0]["id"].as_str().unwrap();
        desk.bridge.push(&reply(id, 10009, "done", 950));
        let bought = deal(950, 950, ticket, "buy", "in", "expert", 1, 124_000);
        let state = holding(ticket, net);
        desk.read(&state.clone().deal(bought).closed(950, "filled"));
        for _ in 0..3 {
            desk.read(&state);
        }
        assert_eq!(desk.closed(), closed.as_slice(), "{ticket}");
        let dropped = desk.told(&VenueNotice::ExitDropped);
        assert_eq!(dropped, usize::from(closed.is_none()), "{ticket}");
    }
}

/// Listed before its deals, which then come together with those that closed it.
#[test]
fn a_position_opened_and_closed_between_two_deals_reads_ends_the_wait() {
    let (venue, bridge) = connected();
    let mut desk = Desk::of(venue, bridge);
    let _ = (desk.venue).submit(OrderIntent::market(Side::Buy, dec(1)));
    let sent = desk.bridge.take_sent();
    let id = sent[0]["id"].as_str().unwrap();
    desk.bridge.push(&reply(id, 10009, "done", 77));
    desk.read(&long(1));
    let bought = deal(909, 77, 77, "buy", "in", "expert", 1, 124_000);
    desk.read(&long(0).deal(bought).deal(sold(910, 1)).closed(77, "filled"));
    desk.flatten(true);
    desk.read(&long(0));
    assert!(!desk.venue.exit_waits());
    assert!(desk.closes.is_empty());
    assert_eq!(desk.told(&UNLISTED), 0);
}

/// Listed before the bridge read the account again, and missing in the first
/// state after that.
#[test]
fn the_first_whole_state_of_a_log_in_does_not_end_the_wait() {
    for really_closed in [false, true] {
        let (mut venue, bridge) = venue();
        bridge.connect("bridge-1");
        bridge.push(&Snapshot::new().account(Value::Null).line());
        venue.poll();
        venue.tick(0);
        bridge.take_sent();
        let stop = order(501, "sell", "stop", 2, 123_000, MAGIC);
        bridge.push(&long(2).order(stop).line());
        venue.poll();
        let watches = ids(&bridge.take_sent());
        venue.tick(EXIT_WAITS_MS);
        let mut desk = Desk::of(venue, bridge);
        desk.flatten(true);
        assert!(desk.venue.exit_waits() && desk.closes.is_empty());
        for id in watches {
            (desk.bridge).push(&json!({"type": "reply", "id": id, "retcode": null}));
        }
        for _ in 0..4 {
            desk.read(&long(0));
        }
        assert_eq!(desk.told(&UNLISTED), 1);
        if really_closed {
            desk.read(&long(0).deal(sold(910, 2)));
            desk.read(&long(0));
        } else {
            desk.read(&long(2));
        }
        assert_eq!(desk.closes.len(), usize::from(!really_closed));
        assert!(!desk.venue.exit_waits());
    }
}

/// A Close takes no order off, and says none was. Long 2 with a sale of 1 on its
/// way, it closes 1 at once; the sale is refused.
#[test]
fn a_waiting_close_does_not_end_on_a_wrong_list_either() {
    let mut desk = Desk::new(false);
    let _ = (desk.venue).submit(OrderIntent::market(Side::Sell, dec(1)));
    let sale = desk.bridge.take_sent();
    let _ = desk.venue.close(CloseAmount::All);
    desk.answer();
    assert_eq!(desk.closed(), [(77, "1")]);
    let id = sale[0]["id"].as_str().unwrap();
    desk.bridge.push(&reply(id, 10006, "Request rejected", 0));
    let half = deal(910, 900, 77, "sell", "out", "expert", 1, 124_050);
    desk.read(&long(0).deal(half).closed(900, "filled"));
    for _ in 0..4 {
        desk.read(&long(0));
    }
    assert_eq!(desk.closes.len(), 1);
    let waits = VenueNotice::ExitUnlisted { cancels: false };
    assert_eq!((desk.told(&waits), desk.told(&UNLISTED)), (1, 0));
    let again = desk.venue.close(CloseAmount::All);
    assert_eq!(notices(&again), [waits], "pressed again");
    desk.read(&long(1));
    assert_eq!(desk.closed(), [(77, "1"), (77, "1")]);
}

/// The trader accepts what the broker lists. Before he is told of the wait that
/// ends nothing; after it, the exit is over unsent, which is said, and he may
/// trade on.
#[test]
fn an_accepted_difference_ends_a_wait_the_trader_was_told_of() {
    for told in [false, true] {
        let mut desk = Desk::new(true);
        desk.flatten(true);
        desk.read(&long(0));
        assert_eq!(desk.venue.entry_block(), Some(EXIT_WAITS));
        desk.read(&long(0));
        if told {
            desk.read(&long(0));
        }
        assert_eq!(desk.shown(), told);
        let blocked = if told { UNRECONCILED } else { EXIT_WAITS };
        assert_eq!(desk.venue.entry_block(), Some(blocked));
        let before = desk.venue.reconcile().revision;
        desk.accept();
        assert_eq!(desk.venue.exit_waits(), !told);
        assert!(!told || desk.venue.reconcile().revision > before);
        for _ in 0..3 {
            desk.read(&long(0));
        }
        assert_eq!(desk.told(&VenueNotice::ExitDropped), usize::from(told));
        assert_eq!(desk.shown(), !told, "told of it only now");
        if told {
            assert_eq!(desk.venue.entry_block(), None);
        }
        desk.read(&long(2));
        assert_eq!(desk.closed().len(), usize::from(!told));
    }
}

/// The close found nothing and goes out again. Pressed once more meanwhile, the
/// flatten takes only what was open at that press: not what he adds since, nor
/// the other side.
#[test]
fn a_press_while_a_close_goes_out_again_takes_nothing_opened_since() {
    for turned in [false, true] {
        let mut desk = Desk::new(false);
        desk.finds_nothing = true;
        desk.flatten(false);
        desk.finds_nothing = false;
        desk.closes.clear();
        desk.read(&long(2));
        desk.flatten(false);
        assert_eq!(desk.closed(), [(77, "2")], "turned {turned}");
        let resent = deal(910, 900, 77, "sell", "out", "expert", 2, 124_000);
        let (opened, listed) = if turned {
            (
                deal(911, 88, 88, "sell", "in", "client", 1, 124_000),
                holding(88, -1),
            )
        } else {
            (
                deal(911, 88, 88, "buy", "in", "client", 1, 124_000),
                holding(88, 1),
            )
        };
        desk.read(&listed.deal(resent).deal(opened));
        for _ in 0..3 {
            desk.read(&holding(88, if turned { -1 } else { 1 }));
        }
        assert_eq!(desk.closes.len(), 1, "turned {turned}: {:?}", desk.closed());
        assert!(!desk.venue.exit_waits(), "turned {turned}");
        assert_eq!(desk.told(&VenueNotice::ExitDropped), 1, "turned {turned}");
    }
}

/// The bridge's link drops while it waits.
#[test]
fn a_short_gap_does_not_end_the_wait_and_a_long_one_is_said() {
    for (gap, closed) in [(1_000, true), (7_000, false)] {
        let mut desk = Desk::new(true);
        desk.flatten(true);
        for _ in 0..5 {
            desk.read(&long(0));
        }
        desk.bridge.disconnect();
        desk.poll();
        desk.now += gap;
        let events = desk.venue.tick(desk.now);
        desk.said.extend(events);
        desk.bridge.connect("bridge-1");
        desk.poll();
        desk.answer();
        desk.read(&long(0));
        desk.read(&long(2));
        desk.read(&long(2));
        assert_eq!(!desk.closes.is_empty(), closed, "{gap}");
        assert_eq!(desk.told(&VenueNotice::ExitDropped) > 0, !closed, "{gap}");
    }
}
