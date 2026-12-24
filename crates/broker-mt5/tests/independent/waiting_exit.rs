//! How long a waiting exit lives out of reach. Six seconds after the press it
//! is dropped and said so, and never closes what is open when the account is read again:
//! by then that can be another position.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_trading::{
    BrokerVenue, RejectReason, TradingVenue, VenueEvent, VenueNotice, VenueRequest,
};

use super::desk::{Desk, Exit};
use super::random::log;

/// How the account goes unread, and whether the bridge read the last requests.
#[derive(Debug, Clone, Copy)]
enum Away {
    LogOut {
        reached: bool,
    },
    Link {
        reached: bool,
        same_process: bool,
    },
    /// Connected, and the bridge says nothing.
    Silent {
        reached: bool,
    },
    /// The app itself did not run; the bridge's lines piled up.
    Asleep {
        reached: bool,
    },
}

const AWAYS: [Away; 10] = [
    Away::LogOut { reached: true },
    Away::LogOut { reached: false },
    Away::Link {
        reached: true,
        same_process: true,
    },
    Away::Link {
        reached: false,
        same_process: true,
    },
    Away::Link {
        reached: true,
        same_process: false,
    },
    Away::Link {
        reached: false,
        same_process: false,
    },
    Away::Silent { reached: true },
    Away::Silent { reached: false },
    Away::Asleep { reached: true },
    Away::Asleep { reached: false },
];

/// What happened at the broker meanwhile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum World {
    /// The orders ended unfilled.
    Held,
    /// The orders filled.
    Filled,
    /// The position was closed and this one opened.
    Other(i64),
}

const WORLDS: [World; 5] = [
    World::Held,
    World::Filled,
    World::Other(5),
    World::Other(1),
    World::Other(-3),
];

/// What the exit waits for.
#[derive(Debug, Clone, Copy)]
enum Beside {
    Limit,
    Reverse,
}

fn happen(desk: &mut Desk, world: World) {
    while let Some(at) = (desk.exchange.queue.iter()).position(|order| order.kind != "limit") {
        if world == World::Filled {
            desk.exchange.fill(at, i64::MAX);
        } else {
            desk.exchange.drop_rest(at);
        }
    }
    if let World::Other(net) = world {
        desk.exchange.by_hand(-desk.exchange.net);
        desk.exchange.by_hand(net);
    }
}

/// `gap` milliseconds without a read of the account, `world` in the middle.
fn away(desk: &mut Desk, how: Away, gap: i64, world: World) {
    absent(desk, how, gap, Some(world));
}

/// The same with every order still at the exchange.
fn away_only(desk: &mut Desk, how: Away, gap: i64) {
    absent(desk, how, gap, None);
}

fn absent(desk: &mut Desk, how: Away, gap: i64, world: Option<World>) {
    let steps = gap / 500;
    match how {
        Away::LogOut { .. } => desk.exchange.logged_out = true,
        Away::Link { reached, .. } => {
            desk.exchange.mute = true;
            if reached {
                desk.exchange.accept();
            }
            let _never_read = desk.exchange.bridge.take_sent();
            desk.exchange.bridge.disconnect();
            desk.poll();
        }
        Away::Silent { reached } | Away::Asleep { reached } => {
            if reached {
                desk.exchange.accept();
            }
        }
    }
    for step in 0..steps {
        match how {
            Away::LogOut { reached: true } => desk.pump(500),
            Away::LogOut { reached: false } => {
                desk.now += 500;
                desk.exchange.now = desk.now;
                desk.exchange.accept_at_most(0);
                desk.exchange.state();
                desk.poll();
            }
            Away::Link { .. } | Away::Silent { .. } => {
                desk.now += 500;
                desk.poll();
            }
            Away::Asleep { .. } => {
                desk.now += 500;
                desk.exchange.now = desk.now;
                desk.exchange.state();
            }
        }
        if let Some(world) = world.filter(|_| step == steps / 2) {
            happen(desk, world);
        }
    }
}

fn back(desk: &mut Desk, how: Away) {
    desk.exchange.logged_out = false;
    if let Away::Link { same_process, .. } = how {
        let name = desk.exchange.new_session(same_process);
        desk.exchange.bridge.connect(&name);
        desk.poll();
    }
    // As the app does each frame: the time first, then the lines that waited.
    BrokerVenue::clock(&mut desk.venue, desk.now);
    desk.poll();
}

/// What the broker was asked since `from`, requests too old left out.
fn asked(desk: &Desk, from: usize, kind: &str) -> Vec<String> {
    (desk.exchange.log[from..].iter())
        .filter(|line| line.starts_with(kind) && !line.contains("expired"))
        .cloned()
        .collect()
}

/// The exit was said to be over, unfinished or not sent.
fn told(desk: &Desk) -> bool {
    (desk.said.iter()).any(|event| {
        matches!(
            event,
            VenueEvent::Notice(
                VenueNotice::ExitDropped
                    | VenueNotice::ExitCut { .. }
                    | VenueNotice::NotSent {
                        request: VenueRequest::Close
                    }
            )
        )
    })
}

fn notices(desk: &Desk) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for event in &desk.said {
        if let VenueEvent::Notice(notice) = event {
            all.push(notice.to_string());
        }
    }
    all.dedup();
    all
}

/// Every word of it, one line per event.
fn words(desk: &Desk) -> Vec<String> {
    (desk.said.iter())
        .map(|event| match event {
            VenueEvent::Notice(notice) => notice.to_string(),
            VenueEvent::Rejected(reason) => format!("refused: {reason}"),
            other => format!("{other:?}"),
        })
        .collect()
}

/// One waiting exit through one absence. Answers the case and its fault.
fn one(beside: Beside, exit: Exit, how: Away, gap: i64, world: World) -> (String, Option<String>) {
    let case = format!("{beside:?}, {exit:?}, {how:?}, {gap} ms, {world:?}");
    let mut desk = Desk::new(2);
    match beside {
        Beside::Limit => desk.limit(1),
        Beside::Reverse => desk.order(-4),
    }
    desk.pump(100);
    desk.said.clear();
    desk.exit(exit);
    let waited = desk.venue.exit_waits();
    away(&mut desk, how, gap, world);
    let (from, net, returned) = (desk.exchange.log.len(), desk.exchange.net, desk.now);
    back(&mut desk, how);
    let mut first = None;
    for _ in 0..80 {
        desk.pump(100);
        let closes = asked(&desk, from, "close");
        if first.is_none() && !closes.is_empty() {
            first = Some((desk.now - returned, closes));
        }
    }
    log(&format!(
        "WAITING EXIT {case}: waited {waited}, {net} at the return, first close {first:?}, told {:?}",
        notices(&desk)
    ));
    let late = gap > 6_000;
    let fault = if late && first.is_some() {
        Some(format!("closed by itself: {first:?}"))
    } else if late && waited && net != 0 && !told(&desk) {
        Some(format!("dropped without a word: {:?}", notices(&desk)))
    } else if late && desk.venue.exit_waits() {
        Some("still waits".to_owned())
    } else {
        None
    };
    if let Some(fault) = fault {
        return (case, Some(format!("{fault}\n  did: {}", desk.log())));
    }
    if !late {
        desk.settle();
        let open = desk.flat().err().filter(|_| !desk.exit_said());
        if open.is_some() && !matches!(world, World::Other(_)) {
            return (case, open.map(|why| format!("open without a word: {why}")));
        }
    }
    // A new press closes what is there now, once.
    desk.exit(Exit::Flatten);
    desk.settle();
    let end = desk.flat().err();
    (case, end.map(|why| format!("after a new press: {why}")))
}

fn all(gaps: &[i64]) {
    let (mut wrong, mut cases) = (Vec::new(), 0);
    for (beside, exit) in [
        (Beside::Limit, Exit::Flatten),
        (Beside::Reverse, Exit::Flatten),
        (Beside::Reverse, Exit::Close),
    ] {
        for how in AWAYS {
            for gap in gaps {
                for world in WORLDS {
                    let (case, fault) = one(beside, exit, how, *gap, world);
                    cases += 1;
                    wrong.extend(fault.map(|why| format!("{case}: {why}")));
                }
            }
        }
    }
    log(&format!(
        "WAITING EXIT {gaps:?}: {} of {cases} wrong",
        wrong.len()
    ));
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Back in time, the exit is finished or said not to be.
#[test]
fn an_exit_read_again_within_its_life_is_finished_or_said() {
    all(&[3_000, 5_000]);
}

/// Back too late, nothing is closed without a new press.
#[test]
fn an_exit_read_again_too_late_never_closes_by_itself() {
    all(&[7_000, 10_000, 60_000]);
}

/// The account is read all along: an order accepted and then neither listed
/// nor filled holds the exit back no longer than the wait for lost orders.
#[test]
fn an_exit_whose_order_is_never_heard_of_again_ends_by_itself() {
    let mut desk = Desk::new(2);
    desk.order(-4);
    desk.pump(100);
    desk.exchange.queue.clear();
    desk.said.clear();
    desk.exit(Exit::Flatten);
    let pressed = desk.now;
    while desk.venue.exit_waits() && desk.now - pressed < 30_000 {
        desk.pump(100);
    }
    let lived = desk.now - pressed;
    log(&format!(
        "WAITING EXIT order gone, lived {lived} ms: {:?}",
        notices(&desk)
    ));
    assert!(lived <= 10_000, "{lived} ms");
    desk.settle();
    assert_eq!(desk.flat(), Ok(()));
}

/// Logged in, an exit has no age: beside an order the broker still lists it
/// waits, and closes what that order leaves.
#[test]
fn an_exit_beside_an_order_still_listed_waits_and_then_ends_flat() {
    let mut desk = Desk::new(2);
    desk.order(-4);
    desk.pump(100);
    desk.said.clear();
    desk.exit(Exit::Flatten);
    for _ in 0..200 {
        desk.pump(100);
    }
    log(&format!(
        "WAITING EXIT order listed for 20 s: waits {}, closes on their way {}, entries refused with {:?}, said {:?}",
        desk.venue.exit_waits(),
        desk.venue.closes_in_flight(),
        desk.venue.entry_block(),
        words(&desk)
    ));
    let before = desk.said.len();
    desk.exit(Exit::Flatten);
    log(&format!(
        "WAITING EXIT pressed again: {:?}",
        &words(&desk)[before..]
    ));
    assert!(desk.venue.exit_waits() || told(&desk), "{:?}", desk.said);
    desk.exchange.fill_all();
    desk.settle();
    if told(&desk) {
        desk.exit(Exit::Flatten);
        desk.settle();
    }
    assert_eq!(desk.flat(), Ok(()));
}

/// A Reverse the bridge never read does not go out when it is back late.
#[test]
fn a_reverse_never_read_is_not_sent_late() {
    let mut wrong = Vec::new();
    for how in AWAYS {
        let (Away::LogOut { reached }
        | Away::Link { reached, .. }
        | Away::Silent { reached }
        | Away::Asleep { reached }) = how;
        if reached {
            continue;
        }
        for gap in [3_000, 10_000] {
            for world in [World::Held, World::Other(5), World::Other(-3)] {
                let mut desk = Desk::new(2);
                desk.said.clear();
                desk.order(-4);
                away(&mut desk, how, gap, world);
                let (from, net) = (desk.exchange.log.len(), desk.exchange.net);
                back(&mut desk, how);
                for _ in 0..80 {
                    desk.pump(100);
                }
                let sent = asked(&desk, from, "submit");
                let said = desk.said_unknown()
                    || (desk.said.iter()).any(|event| matches!(event, VenueEvent::Rejected(_)));
                let case = format!("{how:?}, {gap} ms, {world:?}, {net}: sent {sent:?}");
                log(&format!("LATE REVERSE {case}, said {said}"));
                if gap > 6_000 && !sent.is_empty() || sent.is_empty() && !said {
                    wrong.push(format!("{case}, {:?}", desk.said));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Back in reach before the exit is too old, beside an order still listed: it
/// has no age from then on, and closes what that order leaves, however late.
#[test]
fn an_exit_back_just_in_time_is_not_dropped_later() {
    let mut wrong = Vec::new();
    for how in AWAYS {
        if matches!(
            how,
            Away::Link {
                same_process: false,
                ..
            }
        ) {
            continue;
        }
        let mut lost_from = None;
        for gap in (3_000..7_000).step_by(500) {
            for offset in [0, 100, 200, 300, 400] {
                let mut desk = Desk::new(2);
                desk.order(-4);
                desk.pump(100);
                desk.said.clear();
                desk.exit(Exit::Flatten);
                away_only(&mut desk, how, gap);
                desk.now += offset;
                back(&mut desk, how);
                for _ in 0..100 {
                    desk.pump(100);
                }
                let (waits, said) = (desk.venue.exit_waits(), told(&desk));
                desk.exchange.fill_all();
                desk.settle();
                let (gone, end) = (gap + offset, desk.exchange.net);
                if said {
                    lost_from = lost_from.or(Some(gone));
                }
                let right = if said {
                    !waits && end == -2
                } else {
                    waits && desk.flat().is_ok()
                };
                if !right || (gone <= 5_500 && said) || (gone >= 6_000 && !said) {
                    wrong.push(format!(
                        "{how:?}, {gone} ms: waits {waits}, said {said}, ends {end}, {:?}",
                        words(&desk)
                    ));
                }
            }
        }
        log(&format!(
            "WAITING EXIT {how:?}: dropped from {lost_from:?} ms"
        ));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The broker does not cancel the resting order: the Flatten still closes the
/// position, the order stays shown, and that it was not cancelled is said.
#[test]
fn a_cancel_the_broker_refuses_holds_no_flatten_back_in_silence() {
    let mut wrong = Vec::new();
    for code in [10_006, 10_018, 10_029, 10_012, 10_011] {
        for limit in [1, -1, -2] {
            let mut desk = Desk::new(2);
            desk.limit(limit);
            desk.pump(100);
            desk.exchange.cancel_code = Some(code);
            desk.said.clear();
            desk.exit(Exit::Flatten);
            let pressed = desk.now;
            let mut flat_after = None;
            for _ in 0..200 {
                desk.pump(100);
                while let Some(at) = (desk.exchange.queue.iter()).position(|order| order.close) {
                    desk.exchange.fill(at, i64::MAX);
                }
                if desk.exchange.net == 0 && flat_after.is_none() {
                    flat_after = Some(desk.now - pressed);
                }
            }
            let shown = desk.venue.working_orders().len();
            let of_cancel = |event: &VenueEvent| match event {
                VenueEvent::Notice(VenueNotice::OutcomeUnknown { request, .. })
                | VenueEvent::Rejected(
                    RejectReason::Unclear { request, .. }
                    | RejectReason::Venue {
                        request: Some(request),
                        ..
                    },
                ) => *request == VenueRequest::Cancel,
                _ => false,
            };
            let said = desk.said.iter().any(of_cancel);
            let case = format!(
                "{code}, limit {limit}: flat after {flat_after:?} ms, waits {}, {shown} order shown, said {:?}",
                desk.venue.exit_waits(),
                words(&desk)
            );
            log(&format!("REFUSED CANCEL {case}"));
            if flat_after.is_none() || shown != 1 || !said || desk.venue.exit_waits() {
                wrong.push(case);
                continue;
            }
            desk.exchange.cancel_code = None;
            desk.exit(Exit::Flatten);
            desk.pump(100);
            desk.pump(100);
            if !desk.exchange.queue.is_empty() || !desk.venue.working_orders().is_empty() {
                wrong.push(format!("still rests after a new press: {case}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
