//! Thousands of random sessions, each ended by one Flatten. The seeds are
//! fixed, so every run takes the same cases; set `QUANTICK_TEST_SEED` for others.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestError, TestRunner};
use quantick_broker_mt5::machine::{CLOSE_PENDING, EXIT_WAITS};
use quantick_trading::{BrokerVenue, RejectReason, TradingVenue, VenueEvent};

use super::desk::{Desk, Exit};
use super::exchange::{Answer, Exchange};

/// Both found a position left open without a word.
const SEEDS: [u64; 2] = [1_798_086_535_111_236_457, 1_798_087_019_551_374_901];
/// Each found a limit that still rested at the broker and was not listed.
const LATE_SEEDS: [u64; 5] = [
    1_798_100_640_632_664_893,
    1_798_100_640_632_664_894,
    1_798_101_127_790_980_900,
    1_798_101_127_790_980_901,
    1_798_101_741_813_867_501,
];
const CASES: u32 = 5_000;

/// Take the cases of each seed and report the smallest failure of each.
fn try_all<S: Strategy>(
    seeds: &[u64],
    strategy: &S,
    run: impl Fn(&S::Value) -> Result<(), String>,
) {
    let given = std::env::var("QUANTICK_TEST_SEED").ok();
    let seeds = given.map_or_else(|| seeds.to_vec(), |seed| vec![seed.parse().unwrap()]);
    let mut failures = Vec::new();
    for seed in seeds {
        let mut runner = TestRunner::new(Config {
            cases: CASES,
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
    /// The own position line stops reading, or reads again.
    Garble(bool),
    /// The terminal cannot list the account, or can again.
    ListsFail(bool),
    /// Another account is logged in, or the first one again, and the app has
    /// not heard of it.
    Unheard(bool),
    /// The bridge is the one from before accounts were named.
    OldBridge,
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
    let how = (0_usize..4, goes_out);
    how.prop_map(|(which, goes_out)| {
        Step::Arm(match which {
            0 => Answer::Timeout(goes_out),
            1 => Answer::ServerLost(goes_out),
            2 => Answer::Nothing(goes_out),
            _ => Answer::NoTicket,
        })
    })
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
        Step::Garble(on) => {
            desk.exchange.garbled = on.then(|| ("volume", serde_json::json!("two")));
            desk.pump(100);
        }
        Step::ListsFail(on) => {
            (desk.exchange.logged_out, desk.exchange.lists_fail) = (on, on);
            desk.pump(100);
        }
        Step::Unheard(true) => desk.exchange.other_login = true,
        // Nobody logs in there and back in less.
        Step::Unheard(false) => {
            if desk.exchange.other_login {
                for _ in 0..7 {
                    desk.pump(1_000);
                }
            }
            desk.exchange.other_login = false;
        }
        Step::OldBridge => desk.exchange.names = false,
        Step::Hang(reached) => desk.hang(reached),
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

/// The first account is logged in, and the app has heard of it.
fn home(desk: &mut Desk) {
    take(desk, Step::Unheard(false));
    desk.exchange.other_login = false;
    if (desk.venue.account()).is_some_and(|account| account.login == 7) {
        for _ in 0..4 {
            desk.pump(100);
        }
    }
}

/// Take the steps, press Flatten, take what happens after it, and let
/// everything end. One left open has to be said, and one more press at a time
/// has to end it.
fn session(start: i64, steps: &[Step], after: &[Step]) -> Result<(), String> {
    let away = (steps.iter().chain(after)).any(|step| matches!(step, Step::Unheard(true)));
    let mut desk = Desk::new(start);
    for step in steps {
        take(&mut desk, *step);
    }
    desk.exchange.logged_out = false;
    home(&mut desk);
    for press in 0..8 {
        if press == 4 {
            desk.exchange.answers.clear();
            desk.exchange.garbled = None;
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
            home(&mut desk);
        }
        desk.exchange.withhold = false;
        for _ in 0..4 {
            desk.pump(100);
        }
        let quiet = desk.venue.in_flight() == 0 && !desk.venue.exit_waits();
        if quiet && desk.forgotten_orders() > 0 && !desk.said_unknown() {
            return Err(format!("an order rests and is not shown: {}", desk.log()));
        }
        desk.settle();
        let end = desk.flat();
        if end.is_ok() {
            return Ok(());
        }
        let settled = desk.venue.in_flight() == 0 && !desk.venue.exit_waits();
        let crossed = !desk.exchange.crossed.is_empty();
        // Flat, with an order still shown that the broker has not: the
        // reconciliation reports it.
        if settled && !crossed && desk.exchange.net == 0 && desk.shown() == 0 {
            return Ok(());
        }
        // Another log-in ends an exit on its way, and is said by itself. Older
        // than this change, as is a second close beside an unclear one when
        // the other account was there for less than the wait.
        let said = desk.exit_said() || away;
        let known = desk.shown() == desk.exchange.net || desk.venue.position_unknown();
        let shown = known && !crossed;
        if !(said && shown && settled) {
            return end.map_err(|why| format!("press {}: {why}", press + 1));
        }
    }
    Err(format!("still open after 8 presses: {:?}", desk.flat()))
}

fn sessions(step: impl Strategy<Value = Step>, after: Option<BoxedStrategy<Step>>) {
    sessions_of(&SEEDS, step, after);
}

fn sessions_of(
    seeds: &[u64],
    step: impl Strategy<Value = Step>,
    after: Option<BoxedStrategy<Step>>,
) {
    let most = if after.is_some() { 8 } else { 1 };
    let after = after.unwrap_or_else(|| Just(Step::Pump).boxed());
    let strategy = (
        -3_i64..=3,
        prop::collection::vec(step, 1..18),
        prop::collection::vec(after, 0..most),
    );
    try_all(seeds, &strategy, |(start, steps, after)| {
        session(*start, steps, after)
    });
}

/// Presses, refusals, fills in parts, orders dropped, reads torn by a fill.
#[test]
fn whatever_the_market_does_the_last_flatten_ends_flat() {
    sessions(prop_oneof![press(), market()], None);
}

/// And the link, the bridge and the terminal's login come and go.
#[test]
fn whatever_the_link_does_the_last_flatten_ends_flat() {
    sessions(prop_oneof![press(), market(), link()], None);
}

/// And stops fill and answers say nothing, before an exit as during it.
#[test]
fn whatever_the_answers_say_the_last_flatten_ends_flat() {
    let step = prop_oneof![4 => press(), 4 => market(), 3 => unsure(), 1 => stops()];
    sessions(step, None);
}

/// And limit orders rest, fill and are cancelled.
#[test]
fn whatever_the_limits_do_the_last_flatten_ends_flat() {
    let step = prop_oneof![3 => press(), 2 => limit(), 5 => market()];
    sessions(step, None);
}

/// And the terminal lists their deals late.
#[test]
fn whatever_late_deals_do_to_limits_the_last_flatten_ends_flat() {
    let late = any::<bool>().prop_map(Step::Withhold);
    let step = prop_oneof![3 => press(), 3 => limit(), 5 => market(), 2 => late];
    sessions_of(&LATE_SEEDS, step, None);
}

/// A limit of 2 fills 1 and the terminal lists that deal one state late: the
/// 1 left is shown, and Flatten cancels it.
#[test]
fn a_limit_whose_first_deal_is_late_is_shown_and_cancelled() {
    use Step::{Fill, Limit, Pump, Withhold};
    let steps = [
        Limit(2),
        Pump,
        Withhold(true),
        Fill(0, 1),
        Pump,
        Withhold(false),
        Pump,
    ];
    for start in [0, 3] {
        let mut desk = Desk::new(start);
        for step in steps {
            take(&mut desk, step);
        }
        assert_eq!(desk.exchange.queue.len(), 1);
        assert_eq!(desk.venue.working_orders().len(), 1, "from {start}");
        desk.exit(Exit::Flatten);
        for _ in 0..5 {
            desk.pump(100);
        }
        // The close of the position may still be on its way.
        let mut queue = desk.exchange.queue.iter();
        assert!(queue.all(|order| order.kind != "limit"), "from {start}");
        assert!(desk.venue.working_orders().is_empty(), "from {start}");
    }
}

/// Everything above, before the Flatten and after it.
#[test]
fn whatever_happens_after_the_flatten_it_ends_flat() {
    let step = prop_oneof![
        4 => press(), 1 => limit(), 4 => market(), 2 => link(), 2 => unsure(), 1 => stops()
    ];
    let after = prop_oneof![4 => market(), 2 => link(), 2 => unsure(), 1 => stops()].boxed();
    sessions(step, Some(after));
}

/// Deals the terminal lists late, and the kill switch with its own sweep.
#[test]
fn whatever_the_kill_switch_does_the_last_flatten_ends_flat() {
    let kill = prop_oneof![
        1 => any::<bool>().prop_map(Step::Withhold),
        2 => any::<bool>().prop_map(Step::Kill),
    ];
    let step = prop_oneof![4 => press(), 4 => market(), 2 => kill];
    sessions(step, None);
}

/// And the own position line reads or not, the lists fail or not, while
/// orders, fills, unclear answers and the link go on; the last Flatten may
/// find it unread.
#[test]
fn whatever_does_not_read_the_last_flatten_ends_flat() {
    let unread = || {
        prop_oneof![
            3 => any::<bool>().prop_map(Step::Garble),
            1 => any::<bool>().prop_map(Step::ListsFail),
        ]
    };
    let calm = prop_oneof![4 => press(), 1 => limit(), 4 => market(), 3 => unread()];
    sessions(calm, None);
    let rough = prop_oneof![
        4 => press(), 4 => market(), 3 => unread(), 2 => link(), 2 => unsure(), 1 => stops()
    ];
    let after = prop_oneof![4 => market(), 2 => unread(), 1 => link(), 1 => unsure()].boxed();
    sessions(rough, Some(after));
}

/// And another account logs in at any moment, heard of or not, with the kill
/// switch and unclear answers.
#[test]
fn whatever_account_logs_in_the_last_flatten_ends_flat() {
    let account = || {
        prop_oneof![
            3 => any::<bool>().prop_map(Step::Unheard),
            1 => Just(Step::LogOut),
            1 => Just(Step::LogIn),
        ]
    };
    let calm = prop_oneof![4 => press(), 2 => limit(), 4 => market(), 3 => account()];
    sessions(calm, None);
    let rough = prop_oneof![
        4 => press(), 4 => market(), 3 => account(), 2 => link(), 2 => unsure(),
        2 => any::<bool>().prop_map(Step::Kill)
    ];
    let after = prop_oneof![4 => market(), 2 => account(), 1 => link(), 1 => unsure()].boxed();
    sessions(rough, Some(after));
}

/// The app with a bridge that names no account.
#[test]
fn whatever_an_older_bridge_does_the_last_flatten_ends_flat() {
    let step = prop_oneof![
        4 => press(), 4 => market(), 1 => link(), 2 => unsure(),
        1 => Just(Step::OldBridge)
    ];
    sessions(step, None);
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
        assert_eq!(session(start, &steps, &[]), Ok(()), "{start}, {steps:?}");
    }
}
