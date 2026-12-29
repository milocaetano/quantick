//! Independent cases: random sequences of trade mode, login, server, log-out,
//! link drop, exit and kill switch, checked against a small model of an
//! account's name.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::TradeMode;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_engine::Side;
use quantick_trading::CloseAmount;
use quantick_trading::broker::Fact;
use quantick_trading::reconcile::MismatchKind;
use quantick_trading::reconcile::ORDER_IN_DOUBT;
use quantick_trading::{
    BrokerVenue, OrderIntent, TradeOrigin, TradingVenue, VenueEvent, VenueNotice,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use support::{
    LOGIN, MAGIC, SYMBOL, Snapshot, account, connected, deal, dec, notices, only, order, position,
    reply,
};

const MODES: [&str; 4] = ["demo", "real", "contest", "unknown"];
const SERVERS: [&str; 2] = ["Broker-DEMO", "Broker-LIVE"];

/// Login, server and the mode the name holds.
type Name = (u64, &'static str, &'static str);

/// What the terminal is on.
#[derive(Debug, Clone, Copy)]
struct Terminal {
    login: u64,
    server: &'static str,
    mode: &'static str,
    logged_out: bool,
    stop_rests: bool,
    flat: bool,
}

const START: Terminal = Terminal {
    login: LOGIN,
    server: "Broker-DEMO",
    mode: "demo",
    logged_out: false,
    stop_rests: true,
    flat: false,
};

fn state(at: Terminal) -> Snapshot {
    if at.logged_out {
        return Snapshot::new().account(Value::Null);
    }
    let mut facts = account(at.login, at.mode, "exchange");
    facts["server"] = json!(at.server);
    let snapshot = Snapshot::new().account(facts);
    if at.flat {
        return snapshot;
    }
    let snapshot = snapshot.position(position(77, "buy", 2, 125_000, MAGIC));
    if at.stop_rests {
        return snapshot.order(order(501, "sell", "stop", 1, 124_500, MAGIC));
    }
    snapshot
}

/// The type of a sent line. A request asked again after a dropped link, for
/// its remembered answer only, executes nothing and is named apart.
fn kind_of(line: &Value) -> String {
    if line["replay_only"] == json!(true) {
        return "replay".to_owned();
    }
    line["type"].as_str().unwrap_or_default().to_owned()
}

/// The state, the answers to what the venue asks for, and the state again.
/// Gathers the types of every line sent.
fn settle(
    venue: &mut Mt5Venue,
    bridge: &FakeBridgeHandle,
    at: Terminal,
    sent: &mut Vec<String>,
) -> Vec<VenueEvent> {
    let mut events = Vec::new();
    for _ in 0..3 {
        bridge.push(&state(at).line());
        events.extend(venue.poll());
        let lines = bridge.take_sent();
        let mut watched = false;
        for line in &lines {
            sent.push(kind_of(line));
            if line["type"] == "watch" {
                watched = true;
                bridge.push(&json!({"type": "reply", "id": line["id"], "retcode": null}));
            }
        }
        if !watched {
            break;
        }
    }
    events
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }
}

fn named(mode: &'static str) -> &'static str {
    if mode == "unknown" { "real" } else { mode }
}

fn as_mode(mode: &str) -> TradeMode {
    match mode {
        "demo" => TradeMode::Demo,
        "real" => TradeMode::Real,
        "contest" => TradeMode::Contest,
        _ => TradeMode::Unknown,
    }
}

fn dropped(events: &[VenueEvent]) -> bool {
    notices(events).iter().any(|notice| {
        matches!(
            notice,
            VenueNotice::ExitDropped | VenueNotice::ExitCut { .. }
        )
    })
}

/// A buy limit on demo whose answer is a timeout.
fn doubted_on_demo() -> (Mt5Venue, FakeBridgeHandle) {
    let (mut venue, bridge) = connected();
    venue.submit(OrderIntent::limit(Side::Buy, dec(1), dec(124_000)));
    let sent = only(&bridge.take_sent(), "submit");
    let id = sent["id"].as_str().expect("an id");
    bridge.push(&reply(id, 10012, "timeout", 0));
    venue.poll();
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT));
    (venue, bridge)
}

/// A venue whose terminal is at `at` from its first state on.
fn started(at: Terminal) -> (Mt5Venue, FakeBridgeHandle) {
    let (mut venue, bridge) = support::venue();
    bridge.connect("bridge-1");
    venue.poll();
    let mut sent = Vec::new();
    settle(&mut venue, &bridge, at, &mut sent);
    venue.tick(0);
    bridge.take_sent();
    (venue, bridge)
}

/// The same buy limit, sent before any mode was read.
fn doubted_unread() -> (Mt5Venue, FakeBridgeHandle) {
    let at = Terminal {
        mode: "unknown",
        ..START
    };
    let (mut venue, bridge) = started(at);
    venue.submit(OrderIntent::limit(Side::Buy, dec(1), dec(124_000)));
    let sent = only(&bridge.take_sent(), "submit");
    let id = sent["id"].as_str().expect("an id");
    bridge.push(&reply(id, 10012, "timeout", 0));
    venue.poll();
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT));
    (venue, bridge)
}

fn run(seed: u64) -> Result<(), String> {
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let late = seed.is_multiple_of(2);
    let (mut venue, bridge) = if late {
        doubted_unread()
    } else {
        doubted_on_demo()
    };
    let doubted: Name = (LOGIN, "Broker-DEMO", "demo");
    let mut at = START;
    if late {
        at.mode = "unknown";
    }
    // The login, server and mode last kept, and the mode last read of each
    // login and server.
    let mut known = (LOGIN, "Broker-DEMO", at.mode);
    let mut memory = BTreeMap::new();
    if !late {
        memory.insert((LOGIN, "Broker-DEMO"), "demo");
    }
    let mut pressed: Option<Name> = None;
    let mut halted = false;
    let mut history = Vec::new();
    // The closes with no answer: their name, and whether no mode was read.
    let mut unclear: Vec<(Name, bool)> = Vec::new();
    let mut now = 0;
    let mut sent = Vec::new();
    settle(&mut venue, &bridge, at, &mut sent);
    for step in 0..40 {
        let waited = venue.core().exit_waits();
        let mut sent = Vec::new();
        let mut events = Vec::new();
        let action = random.below(14);
        match action {
            0..=2 => at.mode = MODES[random.below(4) as usize],
            3 => at.login = LOGIN + random.below(2),
            4 => at.server = SERVERS[random.below(2) as usize],
            5 => at.logged_out = !at.logged_out,
            6 => {
                bridge.disconnect();
                events.extend(venue.poll());
                bridge.connect("bridge-1");
                events.extend(venue.poll());
            }
            7 => {
                events.extend(venue.flatten());
                if venue.core().exit_waits() {
                    pressed = Some((known.0, known.1, named(known.2)));
                }
                for line in bridge.take_sent() {
                    let kind = kind_of(&line);
                    if kind == "close" {
                        pressed = Some((known.0, known.1, named(known.2)));
                    }
                    sent.push(kind);
                }
            }
            8 => at.stop_rests = !at.stop_rests,
            9 => at.flat = !at.flat,
            10 => {
                halted = !halted;
                events.extend(if halted { venue.halt() } else { venue.resume() });
                halted = venue.halted();
            }
            12 | 13 => {
                let name: Name = (known.0, known.1, named(known.2));
                let stands = unclear
                    .iter()
                    .any(|(of, any)| (of.0, of.1) == (name.0, name.1) && (*any || of.2 == name.2));
                let pressed_events = venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
                let warned = notices(&pressed_events).iter().any(|notice| {
                    matches!(
                        notice,
                        VenueNotice::SecondClose | VenueNotice::ClosedBeside { .. }
                    )
                });
                events.extend(pressed_events);
                for line in bridge.take_sent() {
                    let kind = kind_of(&line);
                    if kind == "close" {
                        if stands && !warned && !at.logged_out {
                            return Err(format!(
                                "seed {seed}: a second close with no warning on {name:?}\n{}",
                                history.join("\n")
                            ));
                        }
                        pressed = Some(name);
                        let id = line["id"].as_str().unwrap_or_default();
                        bridge.push(&reply(id, 10012, "timeout", 0));
                        unclear.push((name, known.2 == "unknown"));
                    }
                    sent.push(kind);
                }
                events.extend(venue.poll());
                if venue.core().exit_waits() {
                    pressed = Some(name);
                }
            }
            _ => {}
        }
        history.push(format!("{step}: action {action} {at:?}"));
        let fail = |why: String| Err(format!("seed {seed}: {why}\n{}", history.join("\n")));

        let mut changed = false;
        if !at.logged_out {
            let mode = if at.mode == "unknown" {
                memory
                    .get(&(at.login, at.server))
                    .copied()
                    .unwrap_or("unknown")
            } else {
                memory.insert((at.login, at.server), at.mode);
                at.mode
            };
            changed = (known.0, known.1, named(known.2)) != (at.login, at.server, named(mode));
            known = (at.login, at.server, mode);
        }
        events.extend(settle(&mut venue, &bridge, at, &mut sent));
        now += 100;
        events.extend(venue.tick(now));
        for line in bridge.take_sent() {
            sent.push(kind_of(&line));
        }

        let name: Name = (known.0, known.1, named(known.2));
        let said = notices(&events).contains(&VenueNotice::AccountChanged);
        if said != changed {
            return fail(format!("account change said {said}, expected {changed}"));
        }
        let closed = sent.iter().any(|kind| kind == "close");
        if closed && pressed != Some(name) {
            return fail(format!("a close pressed on {pressed:?} went to {name:?}"));
        }
        if changed && venue.core().exit_waits() {
            return fail("an exit waits over an account change".to_owned());
        }
        let gone = waited && !venue.core().exit_waits();
        if gone && !closed && !dropped(&events) && !at.flat && !at.logged_out && action < 7 {
            return fail(format!("a waiting exit left without a word: {events:?}"));
        }
        if !at.logged_out {
            let mode = venue.account().map(|facts| facts.trade_mode);
            if mode != Some(as_mode(known.2)) {
                return fail(format!("mode read {mode:?}, expected {}", known.2));
            }
            let block = venue.entry_block();
            // Sent before any mode was read: every mode of its login and server.
            let held = if late {
                (name.0, name.1) == (doubted.0, doubted.1)
            } else {
                name == doubted
            };
            if held && block.is_none() {
                return fail("entries are open over the order in doubt".to_owned());
            }
            if !held && block == Some(ORDER_IN_DOUBT) {
                return fail(format!("the doubt holds {name:?}"));
            }
        }
        if venue.core().doubt_on().is_none() {
            return fail("the order in doubt is forgotten".to_owned());
        }
        if venue.halted() != halted {
            return fail("the kill switch moved by itself".to_owned());
        }
    }
    Ok(())
}

#[test]
fn random_sequences_keep_every_name_to_itself() {
    let failed: Vec<String> = (1..=3_000).filter_map(|seed| run(seed).err()).collect();
    let mut shortest: Vec<&String> = failed.iter().collect();
    shortest.sort_by_key(|why| why.len());
    shortest.truncate(4);
    assert!(
        failed.is_empty(),
        "{} seeds failed; shortest:\n{shortest:#?}",
        failed.len()
    );
}

#[test]
fn the_lock_owners_case_demo_real_demo_sends_nothing_on_real() {
    let (mut venue, bridge) = connected();
    let mut sent = Vec::new();
    let mut at = START;
    settle(&mut venue, &bridge, at, &mut sent);
    venue.flatten();
    assert!(venue.core().exit_waits());
    bridge.take_sent();
    sent.clear();

    at.mode = "real";
    let events = settle(&mut venue, &bridge, at, &mut sent);
    assert!(dropped(&events), "{events:?}");
    at.stop_rests = false;
    for _ in 0..5 {
        settle(&mut venue, &bridge, at, &mut sent);
    }
    at.mode = "demo";
    for _ in 0..5 {
        settle(&mut venue, &bridge, at, &mut sent);
    }
    assert!(!sent.iter().any(|kind| kind == "close"), "{sent:?}");
}

/// The mode last read for a login and server, with another login between.
#[test]
fn an_unreadable_mode_after_another_login_keeps_the_last_known_one() {
    let (mut venue, bridge) = doubted_on_demo();
    let mut sent = Vec::new();
    let mut at = START;
    at.flat = true;
    settle(&mut venue, &bridge, at, &mut sent);
    at.login = LOGIN + 1;
    settle(&mut venue, &bridge, at, &mut sent);
    (at.login, at.mode) = (LOGIN, "unknown");
    settle(&mut venue, &bridge, at, &mut sent);
    let mode = venue.account().map(|facts| facts.trade_mode);
    let block = venue.entry_block();
    assert_eq!(
        (mode, block),
        (Some(TradeMode::Demo), Some(ORDER_IN_DOUBT)),
        "demo, then another login, then the first one with no readable mode"
    );
}

/// A real account, its mode read or not yet, a visit to the demo account of
/// the same login and server, and back: a close with no clear answer still
/// stands before a second one. `real` is the control.
#[test]
fn an_unclear_close_on_the_real_account_is_still_there_after_a_visit_to_demo() {
    let mut lost = Vec::new();
    for first in ["real", "unknown"] {
        let mut at = Terminal {
            mode: first,
            stop_rests: false,
            ..START
        };
        let (mut venue, bridge) = started(at);
        venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
        let close = only(&bridge.take_sent(), "close");
        let id = close["id"].as_str().expect("an id");
        bridge.push(&reply(id, 10012, "timeout", 0));
        venue.poll();
        assert_eq!(venue.unclear_closes().len(), 1, "{first}: unclear");

        let mut sent = Vec::new();
        (at.mode, at.flat) = ("demo", true);
        settle(&mut venue, &bridge, at, &mut sent);
        (at.mode, at.flat) = ("real", false);
        settle(&mut venue, &bridge, at, &mut sent);
        sent.clear();
        venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
        sent.extend(bridge.take_sent().iter().map(kind_of));
        if sent.iter().any(|kind| kind == "close") {
            lost.push(first);
        }
    }
    assert!(
        lost.is_empty(),
        "a second close went out with no warning, first read as {lost:?}"
    );
}

/// The "not sent" lines shown, each with whether it says cancels went.
fn unsent_lines(venue: &Mt5Venue) -> Vec<bool> {
    let report = venue.core().reconcile_report();
    report
        .mismatches
        .iter()
        .filter_map(|line| match &line.kind {
            MismatchKind::ExitUnsent { cancels, .. } => Some(*cancels),
            _ => None,
        })
        .collect()
}

/// A real account's exit is dropped by the move to demo. A close done on demo
/// takes nothing off it, and a close on real does: so the line is real's.
#[test]
fn the_real_line_and_its_cancels_outlive_a_close_on_demo() {
    for first in ["real", "unknown"] {
        let mut at = Terminal {
            mode: first,
            ..START
        };
        let (mut venue, bridge) = started(at);
        venue.flatten();
        assert!(venue.core().exit_waits(), "{first}");
        bridge.take_sent();

        let mut sent = Vec::new();
        (at.mode, at.stop_rests) = ("demo", false);
        settle(&mut venue, &bridge, at, &mut sent);
        assert_eq!(unsent_lines(&venue), [true], "{first}: dropped");

        venue.flatten();
        let close = only(&bridge.take_sent(), "close");
        let id = close["id"].as_str().expect("an id");
        bridge.push(&reply(id, 10009, "Request executed", 900));
        venue.poll();
        at.flat = true;
        for _ in 0..3 {
            settle(&mut venue, &bridge, at, &mut sent);
        }
        assert_eq!(unsent_lines(&venue), [true], "{first}: after demo");

        (at.mode, at.flat) = ("real", false);
        settle(&mut venue, &bridge, at, &mut sent);
        // The real line is the one that says cancels went. The demo account
        // may keep one of its own beside it.
        assert!(
            unsent_lines(&venue).contains(&true),
            "{first}: back on real"
        );

        // A close on the real account takes it off: it was that account's.
        venue.flatten();
        only(&bridge.take_sent(), "close");
        assert!(
            !unsent_lines(&venue).contains(&true),
            "{first}: closed on real"
        );
    }
}

#[derive(Debug, Clone, Copy)]
enum Answer {
    Timeout,
    AnsweredOnDemo,
    Never,
    NewBridge,
}

#[derive(Debug, Clone, Copy)]
enum Visit {
    DemoFlat,
    DemoHolding,
    DemoFlattenedTwice,
    ContestThenDemo,
    LoggedOutThenDemo,
}

/// Flatten on real, a visit elsewhere, and Flatten and Close on real again: no
/// close goes out without the warning.
#[test]
fn no_second_close_goes_out_unwarned_after_any_visit() {
    use Answer::{AnsweredOnDemo, Never, NewBridge, Timeout};
    use Visit::{ContestThenDemo, DemoFlat, DemoFlattenedTwice, DemoHolding, LoggedOutThenDemo};
    let mut failed = Vec::new();
    let visits = [
        DemoFlat,
        DemoHolding,
        DemoFlattenedTwice,
        ContestThenDemo,
        LoggedOutThenDemo,
    ];
    for first in ["real", "unknown"] {
        for answer in [Timeout, AnsweredOnDemo, Never, NewBridge] {
            for visit in visits {
                for back in ["real", "unknown-then-real"] {
                    let case = format!("{first}, {answer:?}, {visit:?}, back {back}");
                    let mut at = Terminal {
                        mode: first,
                        stop_rests: false,
                        ..START
                    };
                    let (mut venue, bridge) = started(at);
                    venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
                    let close = only(&bridge.take_sent(), "close");
                    let id = close["id"].as_str().expect("an id").to_owned();
                    match answer {
                        Timeout => bridge.push(&reply(&id, 10012, "timeout", 0)),
                        NewBridge => {
                            bridge.disconnect();
                            venue.poll();
                            bridge.connect("bridge-2");
                        }
                        AnsweredOnDemo | Never => {}
                    }
                    venue.poll();

                    let mut sent = Vec::new();
                    match visit {
                        ContestThenDemo => {
                            (at.mode, at.flat) = ("contest", true);
                            settle(&mut venue, &bridge, at, &mut sent);
                        }
                        LoggedOutThenDemo => {
                            at.logged_out = true;
                            settle(&mut venue, &bridge, at, &mut sent);
                            at.logged_out = false;
                        }
                        _ => {}
                    }
                    at.mode = "demo";
                    at.flat = matches!(visit, DemoFlat | ContestThenDemo | LoggedOutThenDemo);
                    settle(&mut venue, &bridge, at, &mut sent);
                    if matches!(answer, AnsweredOnDemo) {
                        bridge.push(&reply(&id, 10012, "timeout", 0));
                        venue.poll();
                        settle(&mut venue, &bridge, at, &mut sent);
                    }
                    if matches!(visit, DemoFlattenedTwice) {
                        venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
                        let beside = venue.unclear_closes();
                        venue.flatten_by_hand(&TradeOrigin::Trader, &beside);
                        bridge.take_sent();
                        at.flat = true;
                        settle(&mut venue, &bridge, at, &mut sent);
                    }

                    if back != "real" {
                        (at.mode, at.flat) = ("unknown", false);
                        settle(&mut venue, &bridge, at, &mut sent);
                    }
                    (at.mode, at.flat) = ("real", false);
                    settle(&mut venue, &bridge, at, &mut sent);
                    bridge.take_sent();
                    venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
                    venue.close_by_hand(&TradeOrigin::Trader, CloseAmount::All, &[], "warned");
                    if bridge
                        .take_sent()
                        .iter()
                        .any(|line| kind_of(line) == "close")
                    {
                        failed.push(case);
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{} unwarned: {failed:#?}", failed.len());
}

/// A close answered while nobody is logged in, then seen filled on the demo
/// account: nothing is left unread. `demo` read from the start is the control.
#[test]
fn a_close_sent_before_the_mode_was_read_is_done_once_its_fill_is_seen() {
    let mut stuck = Vec::new();
    for first in ["demo", "unknown"] {
        let mut at = Terminal {
            mode: first,
            stop_rests: false,
            ..START
        };
        let (mut venue, bridge) = started(at);
        venue.flatten();
        let close = only(&bridge.take_sent(), "close");
        let id = close["id"].as_str().expect("an id").to_owned();
        let mut sent = Vec::new();
        at.logged_out = true;
        settle(&mut venue, &bridge, at, &mut sent);
        bridge.push(&reply(&id, 10009, "Request executed", 900));
        venue.poll();

        (at.logged_out, at.mode, at.flat) = (false, "demo", true);
        let filled = || state(at).deal(deal(901, 900, 77, "sell", "out", "expert", 2, 125_000));
        for _ in 0..3 {
            bridge.push(&filled().line());
            venue.poll();
            for line in bridge.take_sent() {
                if line["type"] == "watch" {
                    bridge.push(&json!({"type": "reply", "id": line["id"], "retcode": null}));
                }
            }
        }
        at.logged_out = true;
        settle(&mut venue, &bridge, at, &mut sent);
        let unread = venue.readout(SYMBOL).exit_unread;
        if unread != Fact::No {
            stuck.push((first, unread));
        }
    }
    assert!(stuck.is_empty(), "still unread: {stuck:?}");
}
