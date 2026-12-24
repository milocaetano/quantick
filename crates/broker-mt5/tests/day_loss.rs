//! An independent try at making a real loss vanish from the day or count
//! twice: what the venue tells of closes against what the exchange made.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/desk.rs"]
mod desk;
#[path = "support/exchange.rs"]
mod exchange;

use proptest::prelude::*;
use rust_decimal::Decimal;

use desk::{Desk, Exit};
use exchange::{OTHER, SYMBOL};

/// Every order ends, every deal is read, and the sums must agree.
fn agree(desk: &mut Desk) -> Result<(), String> {
    desk.exchange.logged_out = false;
    desk.exchange.other_login = false;
    desk.exchange.withhold = false;
    desk.pump(100);
    desk.show(SYMBOL);
    desk.settle();
    let (told, made) = (desk.counted(), desk.exchange.realised);
    if (told - made).abs() < Decimal::ONE && !desk.log().contains("WRONG ASSET") {
        return Ok(());
    }
    Err(format!("made {made}, told {told}\n  did: {}", desk.log()))
}

fn long(net: i64) -> Desk {
    Desk::new(net)
}

/// One state shows the position gone before the terminal lists its deal.
fn late_state(desk: &mut Desk) {
    desk.exchange.withhold = true;
    desk.pump(100);
    desk.exchange.withhold = false;
}

#[test]
fn a_late_stop_counts_once() {
    let mut desk = long(2);
    desk.exchange.price = 9_700;
    desk.exchange.stop();
    late_state(&mut desk);
    desk.pump(100);
    assert_eq!(agree(&mut desk), Ok(()));
    assert_eq!(desk.exchange.realised, Decimal::from(-600));
}

/// The stop's deal is read after a new position opened on the same asset.
#[test]
fn a_late_stop_read_after_a_new_entry_still_counts() {
    let mut wrong = Vec::new();
    for entry in [1, 2, -2] {
        let mut desk = long(2);
        desk.exchange.price = 9_700;
        desk.exchange.stop();
        late_state(&mut desk);
        desk.order(entry);
        desk.exchange.accept();
        desk.exchange.fill_all();
        late_state(&mut desk);
        wrong.extend(agree(&mut desk).err().map(|why| format!("{entry}: {why}")));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// A reversal is shown one state before its deal.
#[test]
fn a_late_reversal_still_counts_what_it_closed() {
    let mut desk = long(1);
    desk.order(-2);
    desk.pump(100);
    desk.exchange.price = 9_700;
    desk.exchange.fill_all();
    late_state(&mut desk);
    desk.pump(100);
    assert_eq!(agree(&mut desk), Ok(()));
}

#[test]
fn a_close_filled_in_parts_behind_other_logins_and_assets_counts_once() {
    let mut wrong = Vec::new();
    for (login, away) in [(true, false), (false, true), (true, true)] {
        let mut desk = long(3);
        desk.exit(Exit::Flatten);
        desk.pump(100);
        for price in [9_900, 9_800, 9_700] {
            desk.exchange.other_login = login;
            desk.pump(100);
            desk.pump(100);
            if away {
                desk.show(OTHER);
            }
            desk.exchange.price = price;
            desk.exchange.fill(0, 1);
            desk.pump(100);
            desk.exchange.other_login = false;
            desk.pump(100);
            desk.show(SYMBOL);
            desk.pump(100);
        }
        let case = format!("login {login}, away {away}");
        assert_eq!(desk.exchange.realised, Decimal::from(-600), "{case}");
        wrong.extend(agree(&mut desk).err().map(|why| format!("{case}: {why}")));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The app starts again the same day: the loss from before is history, the
/// position it left closes as news.
#[test]
fn a_restart_counts_nothing_twice_and_loses_nothing_after_it() {
    let mut desk = long(2);
    desk.exchange.price = 9_800;
    desk.part(1);
    desk.settle();
    desk.restart();
    desk.exchange.price = 9_700;
    desk.exit(Exit::Flatten);
    assert_eq!(agree(&mut desk), Ok(()));
    assert_eq!(desk.exchange.realised, Decimal::from(-500));
}

// --- anything, in any order --------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Step {
    Order(i64),
    Flatten,
    Part(i64),
    Pump,
    Fill(usize, i64),
    Price(i64),
    Stop,
    LogOut,
    LogIn,
    OtherLogin,
    Away,
    Home,
    Link {
        executed: bool,
        filled: bool,
        same: bool,
    },
    Restart,
    Torn(usize, i64, bool),
    Late,
}

fn prompt() -> impl Strategy<Value = Step> {
    prop_oneof![
        3 => prop::sample::select(vec![-3_i64, -2, -1, 1, 2, 3]).prop_map(Step::Order),
        2 => Just(Step::Flatten),
        1 => (1_i64..=2).prop_map(Step::Part),
        4 => Just(Step::Pump),
        4 => (0_usize..4, 1_i64..=3).prop_map(|(at, most)| Step::Fill(at, most)),
        3 => (-5_i64..=5).prop_map(|steps| Step::Price(steps * 50)),
        2 => Just(Step::Stop),
        1 => Just(Step::LogOut),
        1 => Just(Step::LogIn),
        1 => Just(Step::OtherLogin),
        2 => Just(Step::Away),
        2 => Just(Step::Home),
        1 => any::<(bool, bool, bool)>()
            .prop_map(|(executed, filled, same)| Step::Link { executed, filled, same }),
        1 => Just(Step::Restart),
    ]
}

fn torn() -> impl Strategy<Value = Step> {
    (0_usize..4, 1_i64..=3, any::<bool>())
        .prop_map(|(at, most, before)| Step::Torn(at, most, before))
}

fn run(start: i64, steps: &[Step]) -> Result<(), String> {
    let mut desk = long(start);
    let mut away = false;
    for step in steps {
        let queued = desk.exchange.queue.len();
        let out = desk.exchange.logged_out || desk.exchange.other_login;
        match *step {
            Step::Order(signed) if !away => desk.order(signed),
            Step::Flatten => desk.exit(Exit::Flatten),
            Step::Part(quantity) => desk.part(quantity),
            Step::Pump => desk.pump(100),
            Step::Fill(at, most) if queued > 0 => desk.exchange.fill(at % queued, most),
            Step::Price(by) => desk.exchange.price += by,
            Step::Stop => desk.exchange.stop(),
            Step::LogOut => {
                desk.exchange.logged_out = true;
                desk.pump(100);
            }
            Step::LogIn => {
                desk.exchange.logged_out = false;
                desk.exchange.other_login = false;
                desk.pump(100);
            }
            Step::OtherLogin => {
                desk.exchange.other_login = true;
                desk.pump(100);
            }
            Step::Away => {
                away = true;
                desk.show(OTHER);
            }
            Step::Home => {
                away = false;
                desk.show(SYMBOL);
            }
            Step::Link {
                executed,
                filled,
                same,
            } => desk.drop_link(executed, filled, same),
            // What closes while the app is off is a known limit: all is read
            // first, on this asset and login.
            Step::Restart if !away && !out => {
                for _ in 0..4 {
                    desk.pump(100);
                }
                desk.restart();
            }
            Step::Torn(at, most, before) if queued > 0 && !away && !out => {
                desk.now += 100;
                desk.exchange.torn_state(at % queued, most, before);
                desk.poll();
            }
            Step::Late => late_state(&mut desk),
            Step::Order(_) | Step::Fill(..) | Step::Restart | Step::Torn(..) => {}
        }
    }
    agree(&mut desk)
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 600,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn with_every_deal_read_with_its_position_the_day_is_exact(
        start in -3_i64..=3,
        steps in prop::collection::vec(prompt(), 1..18),
    ) {
        let end = run(start, &steps);
        prop_assert!(end.is_ok(), "{}", end.unwrap_err());
    }

    #[test]
    fn with_reads_torn_by_a_fill_the_day_is_exact(
        start in -3_i64..=3,
        steps in prop::collection::vec(prop_oneof![5 => prompt(), 1 => torn()], 1..18),
    ) {
        let end = run(start, &steps);
        prop_assert!(end.is_ok(), "{}", end.unwrap_err());
    }

    #[test]
    fn with_deals_a_state_late_the_day_is_exact(
        start in -3_i64..=3,
        steps in prop::collection::vec(prop_oneof![5 => prompt(), 1 => Just(Step::Late)], 1..18),
    ) {
        let end = run(start, &steps);
        prop_assert!(end.is_ok(), "{}", end.unwrap_err());
    }
}
