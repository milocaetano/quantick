//! Thousands of random sessions, each ended by one Flatten. Every property
//! prints its seeds past the test harness's capture: set
//! `QUANTICK_TEST_SEED` to the first of them to take the same cases again.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::Cell;
use std::io::Write as _;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestError, TestRunner};
use quantick_broker_mt5::machine::{CLOSE_PENDING, EXIT_WAITS};
use quantick_trading::{BrokerVenue, RejectReason, TradingVenue, VenueEvent};

use super::desk::{Desk, Exit};
use super::exchange::{Answer, Comments, Exchange};

const BATCHES: u64 = 4;
const CASES: u32 = 5_000;

/// To the job's log even when the test passes.
pub fn log(line: &str) {
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

/// Take `batches` runs of `cases`, each on its own printed seed, and report
/// the smallest failure of every one of them.
pub fn try_all<S: Strategy>(
    name: &str,
    batches: u64,
    cases: u32,
    strategy: &S,
    run: impl Fn(&S::Value) -> Result<(), String>,
) {
    let given = std::env::var("QUANTICK_TEST_SEED").ok();
    let first: u64 = given.map_or_else(
        || {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            u64::from(now.subsec_nanos()) + now.as_secs() * 1_000_000_000
        },
        |seed| seed.parse().unwrap(),
    );
    try_from(first, name, batches, cases, strategy, run);
}

/// The same from the seed `first`.
fn try_from<S: Strategy>(
    first: u64,
    name: &str,
    batches: u64,
    cases: u32,
    strategy: &S,
    run: impl Fn(&S::Value) -> Result<(), String>,
) {
    let began = Instant::now();
    let mut failures = Vec::new();
    for seed in first..first + batches {
        let mut runner = TestRunner::new(Config {
            cases,
            failure_persistence: None,
            rng_seed: RngSeed::Fixed(seed),
            max_shrink_iters: 4_000,
            ..Config::default()
        });
        match runner.run(strategy, |value| run(&value).map_err(TestCaseError::fail)) {
            Ok(()) => {}
            Err(TestError::Fail(why, value)) => {
                failures.push(format!("seed {seed}: {value:?}\n  {why}"));
            }
            Err(abort) => failures.push(format!("seed {seed}: {abort}")),
        }
    }
    log(&format!(
        "RANDOM {name}: seeds {first} to {}, {cases} cases each, {} failed, {} s",
        first + batches - 1,
        failures.len(),
        began.elapsed().as_secs(),
    ));
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Order(i64),
    Limit(i64),
    Press(Exit),
    Part(i64),
    Pump,
    /// The next order or close to arrive is answered like this.
    Arm(Answer),
    Fill(usize, i64),
    Swift(i64),
    DropRest(usize),
    Torn(usize, i64, bool),
    TornStop,
    Stop,
    Wait,
    LogOut,
    LogIn,
    Link {
        executed: bool,
        filled: bool,
        same: bool,
    },
    Hang(usize),
    Withhold(bool),
    Kill(bool),
    Ack,
    Comments(Comments),
}

fn press() -> impl Strategy<Value = Step> {
    prop_oneof![
        3 => prop::sample::select(vec![-3_i64, -2, -1, 1, 2, 3]).prop_map(Step::Order),
        2 => Just(Step::Press(Exit::Close)),
        2 => Just(Step::Press(Exit::Flatten)),
        1 => (1_i64..=3).prop_map(Step::Part),
    ]
}

fn limit() -> impl Strategy<Value = Step> {
    prop::sample::select(vec![-2_i64, -1, 1, 2]).prop_map(Step::Limit)
}

fn market() -> impl Strategy<Value = Step> {
    prop_oneof![
        4 => Just(Step::Pump),
        1 => Just(Step::Arm(Answer::Refuse)),
        3 => (0_usize..4, 1_i64..=3).prop_map(|(at, most)| Step::Fill(at, most)),
        2 => (1_i64..=3).prop_map(Step::Swift),
        1 => (0_usize..4).prop_map(Step::DropRest),
        2 => (0_usize..4, 1_i64..=3, any::<bool>())
            .prop_map(|(at, most, before)| Step::Torn(at, most, before)),
    ]
}

fn link() -> impl Strategy<Value = Step> {
    prop_oneof![
        1 => Just(Step::Wait),
        1 => Just(Step::LogOut),
        1 => Just(Step::LogIn),
        3 => any::<(bool, bool, bool)>()
            .prop_map(|(executed, filled, same)| Step::Link { executed, filled, same }),
        1 => (0_usize..3).prop_map(Step::Hang),
    ]
}

/// Late by less than the six seconds the exit waits for.
fn unsure() -> impl Strategy<Value = Step> {
    let goes_out = prop::sample::select(vec![None, Some(100), Some(500), Some(3_000), Some(5_000)]);
    let how = (0_usize..11, goes_out);
    how.prop_map(|(which, goes_out)| {
        Step::Arm(match which {
            0 => Answer::Timeout(goes_out),
            1 => Answer::ServerLost(goes_out),
            2 => Answer::Nothing(goes_out),
            3 => Answer::Code(10011, goes_out),
            4 => Answer::Code(10023, goes_out),
            5 => Answer::Code(10028, goes_out),
            6 => Answer::Code(19_999, goes_out),
            7 => Answer::Out(10012, true),
            8 => Answer::Out(10011, false),
            9 => Answer::Out(10010, true),
            _ => Answer::NoTicket,
        })
    })
}

/// What the trader does about an order in doubt, and what the broker keeps of
/// our comment on it.
fn doubts() -> impl Strategy<Value = Step> {
    prop_oneof![
        3 => Just(Step::Ack),
        1 => prop::sample::select(vec![
            Comments::Kept,
            Comments::Dropped,
            Comments::Cut(31),
            Comments::Cut(20),
            Comments::Cut(16),
            Comments::Cut(8),
            Comments::Other,
            Comments::NoField,
        ])
        .prop_map(Step::Comments),
    ]
}

fn stops() -> impl Strategy<Value = Step> {
    prop_oneof![Just(Step::Stop), Just(Step::TornStop)]
}

fn take(desk: &mut Desk, step: Step) {
    let queued = desk.exchange.queue.len();
    match step {
        Step::Order(signed) => desk.order(signed),
        Step::Limit(signed) => desk.limit(signed),
        Step::Press(exit) => desk.exit(exit),
        Step::Part(quantity) => desk.part(quantity),
        Step::Pump => desk.pump(100),
        Step::Arm(answer) => desk.exchange.answers.push_back(answer),
        Step::Fill(at, most) if queued > 0 => desk.exchange.fill(at % queued, most),
        Step::Swift(most) => desk.swift(most),
        Step::DropRest(at) if queued > 0 => desk.exchange.drop_rest(at % queued),
        Step::Torn(at, most, before) if queued > 0 => {
            desk.torn(|exchange| exchange.torn_state(at % queued, most, before));
        }
        Step::Fill(..) | Step::DropRest(_) | Step::Torn(..) => {}
        Step::TornStop => desk.torn(Exchange::torn_stop),
        Step::Stop => desk.exchange.stop(),
        Step::Wait => {
            for _ in 0..8 {
                desk.pump(1_000);
            }
        }
        Step::LogOut | Step::LogIn => {
            desk.exchange.logged_out = matches!(step, Step::LogOut);
            desk.pump(100);
        }
        Step::Link {
            executed,
            filled,
            same,
        } => desk.drop_link(executed, filled, same),
        Step::Hang(reached) => desk.hang(reached),
        // Refused while the view settles; he may press again.
        Step::Ack => {
            let _ = desk.ack();
        }
        Step::Comments(kept) => desk.exchange.comments = kept,
        Step::Withhold(on) => desk.exchange.withhold = on,
        Step::Kill(on) => {
            // A sweep beside a close already there may cross it.
            desk.exchange.excused = true;
            let events = if on {
                desk.venue.halt()
            } else {
                desk.venue.resume()
            };
            desk.said.extend(events);
        }
    }
}

/// Press Flatten until the venue takes it: with the link or the login gone it
/// says why it does not.
fn flatten(desk: &mut Desk) -> Result<(), String> {
    for _ in 0..30 {
        desk.said.clear();
        desk.exit(Exit::Flatten);
        let taken = desk.said.iter().all(|event| match event {
            VenueEvent::Rejected(RejectReason::Blocked(why)) => {
                *why == EXIT_WAITS || *why == CLOSE_PENDING
            }
            _ => true,
        });
        if taken {
            return Ok(());
        }
        desk.pump(500);
    }
    Err(format!("never taken: {:?}", desk.said))
}

/// Take the steps, press Flatten, take what happens after it, and let
/// everything end. One left open has to be said, and one more press at a time
/// has to end it. `seen` counts what is reported apart.
fn session(start: i64, steps: &[Step], after: &[Step], seen: &Seen) -> Result<(), String> {
    let mut desk = Desk::new(start);
    for step in steps {
        take(&mut desk, *step);
    }
    desk.exchange.logged_out = false;
    for press in 0..8 {
        if press > 0 {
            count(&seen.pressed_again);
        }
        if press == 4 {
            desk.exchange.answers.clear();
        }
        flatten(&mut desk)?;
        if press == 0 {
            for step in after {
                // A stop beside the last close is a race at the exchange.
                let stop = matches!(step, Step::Stop | Step::TornStop);
                if !stop || desk.venue.exit_waits() {
                    take(&mut desk, *step);
                }
            }
            desk.exchange.logged_out = false;
        }
        desk.exchange.withhold = false;
        for _ in 0..4 {
            desk.pump(100);
        }
        let quiet = desk.venue.in_flight() == 0 && !desk.venue.exit_waits();
        if quiet && desk.forgotten_orders() > 0 && !desk.said_unknown() {
            return Err(format!("a forgotten order rests: {}", desk.log()));
        }
        desk.settle();
        let end = desk.flat();
        if end.is_ok() {
            return Ok(());
        }
        let settled = desk.venue.in_flight() == 0 && !desk.venue.exit_waits();
        let crossed = !desk.exchange.crossed.is_empty();
        // Reported: flat, with an order still shown that the broker has not.
        if settled && !crossed && desk.exchange.net == 0 && desk.shown() == 0 {
            if seen.ghosts.get() == 0 {
                log(&format!(
                    "GHOST {start}, {steps:?}, {after:?}: {}",
                    desk.log()
                ));
            }
            count(&seen.ghosts);
            return Ok(());
        }
        let mut said = desk.exit_said();
        // Reported: a limit in doubt is said, but not that Flatten did not
        // cancel it; it can rest and fill after the exit is over.
        let limits = steps.iter().any(|step| matches!(step, Step::Limit(_)));
        if !said && limits && desk.said_unknown() {
            count(&seen.limit_in_doubt);
            said = true;
        }
        let shown = desk.shown() == desk.exchange.net && !crossed;
        if !(said && shown && settled) {
            return end.map_err(|why| format!("press {}: {why}", press + 1));
        }
    }
    Err(format!("still open after 8 presses: {:?}", desk.flat()))
}

/// What a session showed that is no failure of its own.
#[derive(Debug, Default)]
struct Seen {
    pressed_again: Cell<u32>,
    ghosts: Cell<u32>,
    limit_in_doubt: Cell<u32>,
}

fn count(cell: &Cell<u32>) {
    cell.set(cell.get() + 1);
}

fn sessions(name: &str, step: impl Strategy<Value = Step>, after: Option<BoxedStrategy<Step>>) {
    let most = if after.is_some() { 8 } else { 1 };
    let after = after.unwrap_or_else(|| Just(Step::Pump).boxed());
    let strategy = (
        -3_i64..=3,
        prop::collection::vec(step, 1..18),
        prop::collection::vec(after, 0..most),
    );
    let seen = Seen::default();
    try_all(name, BATCHES, CASES, &strategy, |(start, steps, after)| {
        session(*start, steps, after, &seen)
    });
    log(&format!("RANDOM {name}: {seen:?}"));
}

/// Presses, refusals, fills in parts, orders dropped, reads torn by a fill.
#[test]
fn whatever_the_market_does_the_last_flatten_ends_flat() {
    sessions("market", prop_oneof![press(), market()], None);
}

/// And the link, the bridge and the terminal's login come and go.
#[test]
fn whatever_the_link_does_the_last_flatten_ends_flat() {
    sessions("link", prop_oneof![press(), market(), link()], None);
}

/// And stops fill and answers say nothing, before an exit as during it.
#[test]
fn whatever_the_answers_say_the_last_flatten_ends_flat() {
    let step = prop_oneof![4 => press(), 4 => market(), 3 => unsure(), 1 => stops(), 3 => doubts()];
    sessions("answers", step, None);
}

/// And limit orders rest, fill and are cancelled.
#[test]
fn whatever_the_limits_do_the_last_flatten_ends_flat() {
    let step = prop_oneof![3 => press(), 2 => limit(), 5 => market()];
    sessions("limits", step, None);
}

/// And the terminal lists their deals late.
#[test]
fn whatever_late_deals_do_to_limits_the_last_flatten_ends_flat() {
    sessions("late limits", late_limits(), None);
}

fn late_limits() -> impl Strategy<Value = Step> {
    let late = any::<bool>().prop_map(Step::Withhold);
    prop_oneof![3 => press(), 3 => limit(), 5 => market(), 2 => late]
}

/// The seeds that once ended with an order forgotten, or with a part left open
/// and not said.
#[test]
fn the_seeds_that_forgot_an_order_end_flat() {
    let seen = Seen::default();
    let strategy = (
        -3_i64..=3,
        prop::collection::vec(late_limits(), 1..18),
        prop::collection::vec(Just(Step::Pump).boxed(), 0..1),
    );
    for first in [
        1_798_100_640_632_664_893,
        1_798_101_127_790_980_900,
        1_798_101_741_813_867_501,
    ] {
        let name = format!("late limits again from {first}");
        try_from(
            first,
            &name,
            2,
            CASES,
            &strategy,
            |(start, steps, after)| session(*start, steps, after, &seen),
        );
    }
}

/// A limit of 2 fills 1 and the terminal lists that deal one state late. What
/// still rests at the broker, what the app shows of it and what Flatten does.
#[test]
fn a_limit_whose_first_deal_is_late_is_not_forgotten() {
    use Step::{Fill, Limit, Pump, Withhold};
    for start in [0, 3] {
        let mut desk = Desk::new(start);
        let late = Withhold(true);
        for step in [
            Limit(2),
            Pump,
            late,
            Fill(0, 1),
            Pump,
            Withhold(false),
            Pump,
        ] {
            take(&mut desk, step);
        }
        let shown = desk.venue.working_orders().len();
        let resting = desk.exchange.queue.len();
        desk.said.clear();
        desk.exit(Exit::Flatten);
        for _ in 0..5 {
            desk.pump(100);
        }
        log(&format!(
            "LATE DEAL of a limit, from {start}: {resting} rested, {shown} shown; after Flatten {} rest, {} shown, position {} and {} shown, said {:?}",
            desk.exchange.queue.len(),
            desk.venue.working_orders().len(),
            desk.exchange.net,
            desk.shown(),
            desk.said
        ));
        assert_eq!(shown, resting, "from {start}: before the Flatten");
        assert_eq!(desk.forgotten_orders(), 0, "from {start}: after it");
        assert_eq!(
            desk.exchange
                .queue
                .iter()
                .filter(|o| o.kind == "limit")
                .count(),
            0
        );
        desk.settle();
        assert_eq!(desk.flat(), Ok(()), "from {start}");
    }
}

/// Everything above, before the Flatten and after it.
#[test]
fn whatever_happens_after_the_flatten_it_ends_flat() {
    let step = prop_oneof![
        4 => press(), 1 => limit(), 4 => market(), 2 => link(), 2 => unsure(), 1 => stops(), 2 => doubts()
    ];
    let after = prop_oneof![4 => market(), 2 => link(), 2 => unsure(), 1 => stops()].boxed();
    sessions("after", step, Some(after));
}

/// Deals the terminal lists late, and the kill switch with its own sweep.
#[test]
fn whatever_the_kill_switch_does_the_last_flatten_ends_flat() {
    let kill = prop_oneof![
        1 => any::<bool>().prop_map(Step::Withhold),
        2 => any::<bool>().prop_map(Step::Kill),
    ];
    let step = prop_oneof![4 => press(), 4 => market(), 2 => kill];
    sessions("kill", step, None);
}

/// Found by the property above: deals listed late, then a half-read fill that
/// makes up for them. No position is shown, or only a part.
#[test]
fn late_deals_beside_a_fill_that_makes_up_for_them_end_flat() {
    use Step::{Fill, Limit, Order, Press, Pump, Swift, Torn, Withhold};
    let close = Press(Exit::Close);
    let torn = |most| Torn(0, most, false);
    let cases: [(i64, Vec<Step>); 4] = [
        (
            2,
            vec![Order(2), close, Withhold(true), Swift(1), Swift(1), torn(2)],
        ),
        (3, vec![Withhold(true), Order(3), close, Swift(3), torn(3)]),
        (
            -2,
            vec![
                Order(-1),
                Order(1),
                Withhold(true),
                Pump,
                Fill(1, 1),
                Order(-3),
                Pump,
                Fill(1, 3),
                torn(1),
            ],
        ),
        // Two half-read fills in a row: the late deals come with the first,
        // and the second leaves the gap they left.
        (
            2,
            vec![
                Limit(1),
                Limit(2),
                Withhold(true),
                close,
                Swift(2),
                Pump,
                torn(1),
                torn(2),
            ],
        ),
    ];
    for (start, steps) in cases {
        assert_eq!(
            session(start, &steps, &[], &Seen::default()),
            Ok(()),
            "{start}, {steps:?}"
        );
    }
}
