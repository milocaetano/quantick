//! The own position line stops reading, from the first state on or later:
//! what may be sent meanwhile, and what is left when it reads again.

use quantick_trading::{BrokerVenue, RejectReason, TradingVenue, VenueEvent};
use serde_json::{Value, json};

use super::desk::{Desk, Exit};

fn lines() -> [(&'static str, Value); 5] {
    [
        ("volume", json!("two")),
        ("volume", json!("0")),
        ("side", Value::Null),
        ("price_open", json!("")),
        ("sl", json!(9_000)),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Garble,
    Read,
    Order(i64),
    Limit(i64),
    Press(Exit),
    Stop,
    Hand(i64),
    Fill,
    Torn,
    Link,
    /// The lists fail for one state.
    Lists,
    Restart,
}

const OPS: [Op; 14] = [
    Op::Garble,
    Op::Read,
    Op::Order(1),
    Op::Order(-3),
    Op::Limit(1),
    Op::Press(Exit::Flatten),
    Op::Press(Exit::Close),
    Op::Stop,
    Op::Hand(-1),
    Op::Hand(1),
    Op::Fill,
    Op::Torn,
    Op::Link,
    Op::Lists,
];

fn take(desk: &mut Desk, op: Op, line: &(&'static str, Value)) -> Result<(), String> {
    let (unknown, before) = (desk.venue.position_unknown(), desk.exchange.log.len());
    match op {
        Op::Garble => desk.exchange.garbled = Some(line.clone()),
        Op::Read => desk.exchange.garbled = None,
        Op::Order(signed) => desk.order(signed),
        Op::Limit(signed) => desk.limit(signed),
        Op::Press(exit) => desk.exit(exit),
        Op::Stop => desk.exchange.stop(),
        Op::Hand(signed) => desk.exchange.by_hand(signed),
        Op::Fill => desk.exchange.fill_all(),
        Op::Torn => {
            if !desk.exchange.queue.is_empty() {
                desk.torn(|exchange| exchange.torn_state(0, 1, false));
            }
        }
        Op::Link => desk.drop_link(false, false, true),
        Op::Lists => {
            (desk.exchange.logged_out, desk.exchange.lists_fail) = (true, true);
            desk.pump(100);
            (desk.exchange.logged_out, desk.exchange.lists_fail) = (false, false);
        }
        Op::Restart => desk.restart(),
    }
    desk.pump(100);
    let sized = matches!(op, Op::Order(_) | Op::Limit(_));
    let sent = desk.exchange.log[before..].iter();
    if unknown && sized && sent.clone().any(|line| line.starts_with("submit")) {
        return Err(format!("an entry went while unknown: {}", desk.log()));
    }
    Ok(())
}

fn one(start: i64, first: bool, ops: &[Op], line: &(&'static str, Value)) -> Result<(), String> {
    let mut desk = if first {
        Desk::garbled(start, line.clone())
    } else {
        Desk::new(start)
    };
    desk.exchange.comments = super::exchange::Comments::Kept;
    for op in ops {
        take(&mut desk, *op, line)?;
        let (net, idle) = (desk.exchange.net, desk.venue.is_idle());
        let quiet = desk.exchange.queue.is_empty();
        if quiet && net != 0 && idle {
            desk.pump(100);
            if desk.venue.is_idle() {
                return Err(format!("holds {net} and looks flat after {op:?}"));
            }
        }
    }
    desk.exchange.garbled = None;
    desk.settle();
    if !desk.exchange.crossed.is_empty() {
        return Err(format!("crossed: {:?}", desk.flat()));
    }
    if desk.shown() != desk.exchange.net {
        return Err(format!(
            "reads again, holds {}, shown {}: {}",
            desk.exchange.net,
            desk.shown(),
            desk.log()
        ));
    }
    if desk.doubts() > 0 {
        desk.ack()
            .map_err(|why| format!("no way to acknowledge: {why}"))?;
        desk.pump(100);
    }
    if let Some(why) = desk.venue.entry_block() {
        return Err(format!("entries stay refused: {why}"));
    }
    let want = desk.exchange.net + 1;
    desk.order(1);
    desk.settle();
    if (desk.exchange.net, desk.shown()) != (want, want) {
        return Err(format!(
            "an entry of 1 ends {}, shown {}, wanted {want}: {}",
            desk.exchange.net,
            desk.shown(),
            desk.log()
        ));
    }
    desk.exit(Exit::Flatten);
    desk.settle();
    desk.flat().map_err(|why| format!("not flat: {why}"))
}

fn every(first: bool) {
    let (mut wrong, mut cases) = (Vec::new(), 0_usize);
    let lines = lines();
    for start in [2, -2] {
        for number in 0..OPS.len().pow(4) {
            let ops: Vec<Op> = (0..4)
                .map(|place| OPS[number / OPS.len().pow(place) % OPS.len()])
                .collect();
            if !first && !ops[..3].contains(&Op::Garble) {
                continue;
            }
            cases += 1;
            let line = &lines[number % lines.len()];
            if let Err(why) = one(start, first, &ops, line) {
                wrong.push((why, format!("{start}, {line:?}, {ops:?}")));
            }
        }
    }
    let mut kinds = std::collections::BTreeMap::<String, Vec<String>>::new();
    for (why, case) in &wrong {
        let kind = why.chars().take(22).collect();
        (kinds.entry(kind).or_default()).push(format!("{case}: {why}"));
    }
    let shown: Vec<String> = (kinds.iter())
        .map(|(kind, all)| {
            let some: Vec<_> = all.iter().take(8).cloned().collect();
            format!("== {} {kind}\n{}", all.len(), some.join("\n"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {cases}:\n{}",
        wrong.len(),
        shown.join("\n")
    );
}

#[test]
fn every_sequence_around_a_position_that_stops_reading() {
    every(false);
}

#[test]
fn every_sequence_after_a_first_state_that_did_not_read() {
    every(true);
}

/// Flatten, pressed while it does not read, ends flat and once, whatever the
/// size, and Close is refused aloud; the app may start again in between.
#[test]
fn a_flatten_of_an_unread_position_ends_flat() {
    for start in [1, 2, -3, 50] {
        for line in lines() {
            for (restart, parts) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut desk = Desk::commented(start);
                desk.exchange.garbled = Some(line.clone());
                desk.pump(100);
                if restart {
                    take(&mut desk, Op::Restart, &line).unwrap();
                }
                desk.said.clear();
                desk.exit(Exit::Close);
                assert!(
                    matches!(
                        desk.said[..],
                        [VenueEvent::Rejected(RejectReason::Blocked(_))]
                    ),
                    "{:?}",
                    desk.said
                );
                desk.exit(Exit::Flatten);
                desk.pump(100);
                if parts {
                    desk.exchange.fill(0, 1);
                    desk.pump(100);
                }
                desk.settle();
                assert_eq!(desk.flat(), Ok(()), "{start} {line:?} {restart} {parts}");
                let closes = desk.exchange.log.iter();
                let closes = closes.filter(|line| line.starts_with("close")).count();
                assert_eq!(closes, 1, "{}", desk.log());
                assert_eq!(desk.venue.entry_block(), None, "{start} {line:?} {restart}");
            }
        }
    }
}

/// The broker refuses that Flatten.
#[test]
fn a_refused_flatten_of_an_unread_position_is_said_and_can_be_pressed_again() {
    let mut desk = Desk::commented(2);
    desk.exchange.garbled = Some(("volume", json!("two")));
    desk.pump(100);
    desk.exchange
        .answers
        .push_back(super::exchange::Answer::Refuse);
    desk.exit(Exit::Flatten);
    desk.settle();
    assert_eq!(desk.exchange.net, 2);
    assert!(desk.close_refused(), "{:?}", desk.said);
    desk.exit(Exit::Flatten);
    desk.settle();
    assert_eq!(desk.flat(), Ok(()));
}
