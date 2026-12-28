//! The day's files out of reach by turns, over restarts: what shut the day in a
//! run that could not save it goes on refusing, and files that all read refuse
//! nothing by themselves.

use super::required_tests::{hide, on, told, traded};
use super::unread_day_tests::{lose, read_again};
use super::*;

type Act = fn(&LockHandle);

/// What shuts SIM for the day under [`on`].
const SHUTS: [(&str, Act); 3] = [
    ("kill switch", |lock| lock.trip_day().expect("dated")),
    ("lock now", |lock| lock.lock_now(SIM).expect("dated")),
    ("loss limit", |lock| lose(lock, 1470, 1300)),
];

const SIM: RouteAsset<'static> = RouteAsset {
    route: Route::Sim,
    asset: "WIN",
};

fn shut(lock: &LockHandle) -> bool {
    let entry = flat_entry(1, Some(100));
    [SIM, Route::Sim.into()]
        .iter()
        .any(|at| matches!(lock.judge(*at, Some(&entry)), Answer::Refuse(_)))
}

/// #2751: the record is yesterday's and the day file does not open for a whole
/// run, or for two. It then proves to be today's from before that run.
#[test]
fn what_shut_the_day_beside_yesterdays_record_stands_once_the_day_file_opens() {
    for (row, act) in SHUTS {
        for (runs, late) in [(1, false), (2, false), (2, true)] {
            let row = format!("{row}, {runs} runs, late {late}");
            let home = traded(&on());
            let back = hide(&home, store::RECORD_FILE);
            drop(home.start(tomorrow()));
            back();
            let back = hide(&home, store::DAY_FILE);
            let mut hosted = home.start(tomorrow());
            assert!(!shut(&hosted.handle), "{row}: only yesterday's is known");
            act(&hosted.handle);
            hosted.save();
            for _ in 1..runs {
                hosted = home.start(tomorrow());
                assert!(shut(&hosted.handle), "{row}: out of reach");
            }
            back();
            if late {
                let time = ClockTime::hm(9, 40);
                hosted.handle.tell(at(1480), tomorrow(), time);
                read_again(&hosted);
                hosted.save();
                assert!(shut(&hosted.handle), "{row}: in the same run");
            }
            for _ in 0..2 {
                assert!(shut(&home.start(tomorrow()).handle), "{row}: it opens");
            }
            let next = tomorrow().offset_days(1);
            assert!(!shut(&home.start(next).handle), "{row}: the next session");
        }
    }
}

/// The run that shut the day reads the file itself: nothing was lost, and the
/// refusal is that lock's own.
#[test]
fn a_day_file_that_opens_in_the_run_loses_nothing() {
    let home = traded(&on());
    let back = hide(&home, store::DAY_FILE);
    let hosted = home.start(tomorrow());
    lose(&hosted.handle, 1470, 40);
    hosted.save();
    back();
    hosted.save_at_exit();
    for lock in [&hosted, &home.start(tomorrow())] {
        assert_eq!(told(&lock.handle), None);
        assert_eq!(lock.handle.report().routes[0].result_points, "-40");
        assert_eq!(lock.handle.report().day_unread, None);
    }
}

/// Only one file could take the lock; it is out of reach once the other, which
/// missed it, is back.
#[test]
fn a_lock_only_the_file_out_of_reach_holds_refuses_until_it_opens() {
    for (row, act) in SHUTS {
        for (missed, took) in [
            (store::DAY_FILE, store::RECORD_FILE),
            (store::RECORD_FILE, store::DAY_FILE),
        ] {
            for harm in ["opens", "gone"] {
                let row = format!("{row}, {took} {harm}");
                let home = traded(&on());
                let back = hide(&home, missed);
                let hosted = home.start(today());
                act(&hosted.handle);
                hosted.save();
                back();
                let back = hide(&home, took);
                for _ in 0..2 {
                    let hosted = home.start(today());
                    let why = told(&hosted.handle).unwrap_or_else(|| panic!("{row}"));
                    assert!(why.contains("does not read yet"), "{row}: {why}");
                    assert!(hosted.handle.asset_day(SIM).is_err(), "{row}");
                }
                back();
                if harm == "gone" {
                    std::fs::remove_file(home.file(took)).expect("there");
                }
                for _ in 0..2 {
                    let lock = home.start(today()).handle;
                    assert!(shut(&lock), "{row}");
                    if harm == "opens" {
                        let own = |at| !matches!(lock.judge(at, None), Answer::Refuse(why) if why.rule == crate::order_gate::NO_ANSWER);
                        assert!(own(SIM), "{row}: by its own lock");
                    }
                }
                assert!(!shut(&home.start(tomorrow()).handle), "{row}");
            }
        }
    }
}

/// #2751: a day lost while a lock was on, then the record of that damaged and the
/// day's files held for a moment; one lost before a lock was on still counts from it.
#[test]
fn a_lost_day_is_not_let_go_when_its_files_are_held_for_a_moment() {
    let both = [store::DAY_FILE, store::RECORD_FILE];
    for held in [both.as_slice(), &both[1..]] {
        for in_the_run in [false, true] {
            for locked in [true, false] {
                let row = format!("{held:?}, in the run {in_the_run}, locked {locked}");
                let home = traded(&if locked { on() } else { LockRules::default() });
                home.damage(&both);
                let hosted = home.start(today());
                assert_eq!(told(&hosted.handle).is_some(), locked, "{row}");
                hosted.handle.set_rules(on()).expect("valid");
                hosted.save();
                if locked {
                    home.damage(&[store::REQUIRED_FILE]);
                }
                let backs: Vec<_> = held.iter().map(|name| hide(&home, name)).collect();
                let mut hosted = home.start(today());
                if !in_the_run {
                    hosted = home.start(today());
                }
                backs.into_iter().for_each(|back| back());
                if in_the_run {
                    let time = ClockTime::hm(9, 40);
                    hosted.handle.tell(at(40), today(), time);
                    read_again(&hosted);
                    hosted.save();
                    assert_eq!(told(&hosted.handle).is_some(), locked, "{row}");
                }
                for _ in 0..2 {
                    let hosted = home.start(today());
                    assert_eq!(told(&hosted.handle).is_some(), locked, "{row}");
                }
                assert_eq!(told(&home.start(tomorrow()).handle), None, "{row}");
            }
        }
    }
}

/// Yesterday the required file was damaged with the record out of reach; both day
/// files are then deleted. They were yesterday's.
#[test]
fn a_doubt_of_yesterday_refuses_nothing_today_once_its_files_are_deleted() {
    let home = traded(&on());
    home.damage(&[store::REQUIRED_FILE]);
    let back = hide(&home, store::RECORD_FILE);
    drop(home.start(today()));
    back();
    for name in [store::DAY_FILE, store::RECORD_FILE] {
        std::fs::remove_file(home.file(name)).expect("there");
    }
    assert_eq!(told(&home.start(tomorrow()).handle), None);
}

/// Random days with restarts and either file out of reach for a while, beside the
/// same days on files nothing happens to: what those refuse is refused, and so is
/// nothing else on a day whose files were always there.
#[test]
fn random_days_with_files_out_of_reach_let_nothing_go_that_whole_ones_refuse() {
    let mut seed = 0x2751_u64;
    let mut pick = |most: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % most
    };
    let names = [store::DAY_FILE, store::RECORD_FILE];
    let (mut refused, mut free) = (0, 0);
    for round in 0..15 {
        let homes = [traded(&on()), traded(&on())];
        let mut away = [const { None::<Box<dyn FnOnce()>> }; 2];
        let mut hosted = homes.each_ref().map(|home| home.start(today()));
        let (mut date, mut touched) = (today(), false);
        for step in 0..30_i64 {
            let row = format!("round {round}, step {step}");
            let (act, restart, exit) = (pick(16), pick(4) == 0, pick(2) == 0);
            for (index, name) in names.iter().enumerate() {
                if pick(4) == 0 {
                    away[index] = match away[index].take() {
                        Some(back) => {
                            back();
                            None
                        }
                        None => Some(Box::new(hide(&homes[0], name))),
                    };
                }
            }
            let next = pick(12) == 0;
            if next {
                date = date.offset_days(1);
            }
            let any_away = away.iter().any(Option::is_some);
            touched = any_away || (touched && !next);
            let points = 60 - i64::try_from(pick(400)).expect("small");
            let minutes = u16::try_from(step).expect("small");
            for (index, lock) in hosted.iter_mut().enumerate() {
                let tell = |lock: &store::HostedLock| {
                    let time = ClockTime::hm(9, 30 + minutes);
                    lock.handle.tell(at(40 + step), date, time);
                };
                if restart {
                    if exit {
                        lock.save_at_exit();
                    }
                    *lock = homes[index].open();
                }
                tell(lock);
                if lock.day_to_read().is_some_and(|retry| {
                    lock.join_day(retry.read());
                    true
                }) {
                    lock.save();
                }
                match act {
                    0 => lock.handle.trip_day().expect("dated"),
                    1 => lock.handle.lock_now(SIM).expect("dated"),
                    2..=7 => lose(&lock.handle, 40 + step, -points),
                    _ => {}
                }
                lock.save();
            }
            let [harmed, whole] = [0, 1].map(|index| shut(&hosted[index].handle));
            assert!(harmed || !whole, "{row}: let go");
            assert!(touched || harmed == whole, "{row}: refused for nothing");
            refused += usize::from(whole);
            free += usize::from(!harmed);
        }
        away.into_iter().flatten().for_each(|back| back());
    }
    assert!(refused > 50 && free > 50, "{refused} {free}: both happen");
}
