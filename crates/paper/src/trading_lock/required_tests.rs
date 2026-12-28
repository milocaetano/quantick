//! A lock that should be on and cannot answer: what an entry is told by what is
//! left of the files, over restarts, and the ways back.

use super::unread_day_tests::{lose, read_again};
use super::*;
use crate::order_gate::NO_ANSWER;
use crate::order_gate::tests::failing;
use std::rc::Rc;

impl Home {
    pub(super) fn file(&self, name: &str) -> std::path::PathBuf {
        self.rules.with_file_name(name)
    }

    fn remove(&self, names: &[&str]) {
        for name in names {
            std::fs::remove_file(self.file(name)).expect(name);
        }
    }

    pub(super) fn damage(&self, names: &[&str]) {
        for name in names {
            std::fs::write(self.file(name), DAMAGED).expect(name);
        }
    }

    /// The lock opened on `date`, the files awaited read once more, and saved.
    pub(super) fn start(&self, date: CivilDate) -> store::HostedLock {
        let hosted = self.open();
        hosted.handle.tell(at(30), date, ClockTime::hm(9, 30));
        if hosted.day_to_read().is_some() {
            hosted.handle.tell(at(31), date, ClockTime::hm(9, 31));
            read_again(&hosted);
        }
        hosted.save();
        hosted
    }
}

/// What an entry of one contract is told for want of an answer.
pub(super) fn told(lock: &LockHandle) -> Option<String> {
    match lock.judge(Route::Sim, Some(&flat_entry(1, Some(100)))) {
        Answer::Refuse(why) if why.rule == NO_ANSWER => Some(why.sentence),
        Answer::Pass => None,
        other => panic!("the rules let it go: {other:?}"),
    }
}

const DAY: [&str; 2] = [store::DAY_FILE, store::RECORD_FILE];

/// A folder as a day with a loss of 40 under `rules` leaves it.
pub(super) fn traded(rules: &LockRules) -> Home {
    let home = Home::new("trading-lock-required");
    write_rules(&home.rules, rules);
    let hosted = home.open();
    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    lose(&hosted.handle, 0, 40);
    hosted.save();
    home
}

pub(super) fn on() -> LockRules {
    loss_on(LossBasis::Net, 1200)
}

/// What is done to the files between two starts.
type Harm = fn(&Home);

#[test]
fn a_lock_that_should_be_on_refuses_by_what_is_left_of_its_files_until_it_is_known() {
    let restore = "Press Restore last rules, or save the rules in the lock settings";
    let again = "Save the rules again in the lock settings";
    let session = "Entries come back at the next session";
    // What the entry is told today, and at the next session.
    type Row = (
        &'static str,
        Harm,
        Option<&'static str>,
        Option<&'static str>,
    );
    let rows: [Row; 14] = [
        ("nothing", |_| {}, None, None),
        (
            "rules damaged",
            |home| home.damage(&[store::RULES_FILE]),
            Some(restore),
            Some(restore),
        ),
        (
            "rules gone",
            |home| home.remove(&[store::RULES_FILE]),
            Some(restore),
            Some(restore),
        ),
        (
            "rules empty",
            |home| std::fs::write(&home.rules, " \n").expect("written"),
            Some(restore),
            Some(restore),
        ),
        (
            "rules and their copy damaged",
            |home| home.damage(&[store::RULES_FILE, store::LAST_GOOD_FILE]),
            Some(again),
            Some(again),
        ),
        (
            "rules damaged, copy and record from no build",
            |home| {
                home.damage(&[store::RULES_FILE]);
                home.remove(&[store::LAST_GOOD_FILE, store::REQUIRED_FILE]);
            },
            Some(again),
            Some(again),
        ),
        (
            "rules gone, record damaged",
            |home| {
                home.remove(&[store::RULES_FILE]);
                home.damage(&[store::REQUIRED_FILE]);
            },
            Some(restore),
            Some(restore),
        ),
        (
            "one day file damaged",
            |home| home.damage(&[store::DAY_FILE]),
            None,
            None,
        ),
        (
            "both day files damaged",
            |home| home.damage(&DAY),
            Some(session),
            None,
        ),
        (
            "both day files gone",
            |home| home.remove(&DAY),
            Some(session),
            None,
        ),
        (
            "day file gone, its record damaged",
            |home| {
                home.remove(&[store::DAY_FILE]);
                home.damage(&[store::RECORD_FILE]);
            },
            Some(session),
            None,
        ),
        (
            "an older build's only day file damaged",
            |home| {
                home.damage(&[store::DAY_FILE]);
                home.remove(&[store::RECORD_FILE, store::REQUIRED_FILE]);
            },
            Some(session),
            None,
        ),
        (
            "both day files gone, record damaged",
            |home| {
                home.remove(&DAY);
                home.damage(&[store::REQUIRED_FILE]);
            },
            Some(session),
            None,
        ),
        (
            "record damaged",
            |home| home.damage(&[store::REQUIRED_FILE]),
            None,
            None,
        ),
    ];
    for (row, harm, expected, next) in rows {
        let home = traded(&on());
        harm(&home);
        for start in ["first", "second"] {
            let hosted = home.start(today());
            let why = told(&hosted.handle);
            assert_eq!(why.is_some(), expected.is_some(), "{row} {start}: {why:?}");
            let report = hosted.handle.report();
            assert_eq!(report.routes[0].locked, expected.is_some(), "{row} {start}");
            assert_eq!(report.routes[0].why, why, "{row} {start}");
            if let (Some(why), Some(expected)) = (why, expected) {
                assert!(
                    why.starts_with("your trading lock should be on, but ")
                        && why.contains(" - no new entries; closing and reducing work. ")
                        && why.ends_with(expected),
                    "{row} {start}: {why}"
                );
                assert_eq!(report.routes[0].size_allowed_now.as_deref(), Some("0"));
                assert!(hosted.handle.files_fault(), "{row}: the banner stands");
            }
        }
        // In the same run, and after a restart.
        let hosted = home.start(today());
        hosted
            .handle
            .tell(at(1440), tomorrow(), ClockTime::hm(9, 0));
        let same_run = told(&hosted.handle);
        hosted.save();
        for why in [same_run, told(&home.start(tomorrow()).handle)] {
            assert_eq!(why.is_some(), next.is_some(), "{row}: {why:?}");
        }
    }
}

/// Files as earlier builds and first starts leave them, no lock of which should be
/// on or whose answers are there: no refusal, and no new file without a lock.
#[test]
fn files_that_are_fine_absent_or_from_an_older_build_refuse_nothing() {
    let rows: [(&str, bool, Harm); 9] = [
        ("a first start", false, |home| {
            home.remove(&[store::RULES_FILE, store::LAST_GOOD_FILE]);
            home.remove(&DAY);
        }),
        ("rules all off", false, |_| {}),
        ("no rules file", false, |home| {
            home.remove(&[store::RULES_FILE])
        }),
        ("rules damaged, none on", false, |home| {
            home.damage(&[store::RULES_FILE]);
        }),
        ("days damaged, no rule on", false, |home| home.damage(&DAY)),
        ("a lock on, before the record", true, |home| {
            home.remove(&[store::REQUIRED_FILE]);
        }),
        ("a lock on, before the day's record", true, |home| {
            home.remove(&[store::REQUIRED_FILE, store::RECORD_FILE]);
        }),
        ("a lock on, no day yet", true, |home| {
            home.remove(&[store::REQUIRED_FILE]);
            home.remove(&DAY);
        }),
        ("rules switched off by an older build", true, |home| {
            write_rules(&home.rules, &LockRules::default());
        }),
    ];
    for (row, locked, prepare) in rows {
        let home = traded(&if locked { on() } else { LockRules::default() });
        prepare(&home);
        for date in [today(), today(), tomorrow()] {
            let hosted = home.start(date);
            assert_eq!(told(&hosted.handle), None, "{row}");
            assert!(!hosted.handle.report().routes[0].locked, "{row}");
            if !locked {
                assert!(!home.file(store::REQUIRED_FILE).exists(), "{row}");
            }
        }
    }
}

/// #2734: a day whose files were lost is not known after the next start either.
#[test]
fn a_lost_day_stays_not_known_after_the_next_start_with_or_without_a_lock() {
    let at_sim = RouteAsset::from(Route::Sim);
    for rules in [on(), LockRules::default()] {
        for older_day in [false, true] {
            let home = traded(&rules);
            if older_day {
                let mut day = store::read_day(&home.day).expect("reads").expect("there");
                day.session_date = "2025-01-02".to_owned();
                store::save_day(&home.day, &day).expect("saved");
            } else {
                home.remove(&[store::DAY_FILE]);
            }
            home.damage(&[store::RECORD_FILE]);
            for _ in 0..2 {
                let hosted = home.start(today());
                lose(&hosted.handle, 30, 3);
                hosted.save();
                let day = hosted.handle.asset_day(at_sim);
                assert!(
                    matches!(day, Err(crate::trading_lock::DayUnknown::Unread(_))),
                    "{older_day}: {day:?}"
                );
                assert!(hosted.handle.report().day_unread.is_some());
            }
            assert!(home.start(tomorrow()).handle.asset_day(at_sim).is_ok());
        }
    }
}

/// A file of yesterday's that cannot be opened for a moment, with a close counted
/// before it reads: nothing of today was in it.
#[test]
fn a_close_before_yesterdays_file_reads_does_not_make_it_todays() {
    for file in DAY {
        for recorded in [true, false] {
            let home = traded(&on());
            if !recorded {
                home.remove(&[store::REQUIRED_FILE]);
            }
            let (path, aside) = (home.file(file), home.file("hidden"));
            std::fs::rename(&path, &aside).expect("moved");
            std::fs::create_dir(&path).expect("a folder in its place");
            let hosted = home.open();
            let tell = |minute| {
                let time = ClockTime::hm(9, 0);
                hosted.handle.tell(at(minute), tomorrow(), time);
            };
            tell(1440);
            assert_eq!(told(&hosted.handle), None, "{file} {recorded}");
            lose(&hosted.handle, 1440, 40);
            hosted.save();
            assert_eq!(told(&hosted.handle), None, "{file} {recorded}: a close");
            std::fs::remove_dir(&path).expect("empty");
            std::fs::rename(&aside, &path).expect("moved back");
            tell(1441);
            read_again(&hosted);
            hosted.save();
            assert_eq!(told(&hosted.handle), None, "{file} {recorded}: it reads");
            let report = home.start(tomorrow()).handle.report();
            assert_eq!(report.day_unread, None, "{file} {recorded}");
            assert_eq!(report.routes[0].result_points, "-40", "{file} {recorded}");
        }
    }
}

/// The stricter rules of a day whose loosening waits are in the day files alone.
#[test]
fn a_loosening_that_waits_is_not_todays_when_the_day_is_lost() {
    for actor in [Actor::Agent, Actor::Trader] {
        let home = Home::new("trading-lock-required-wait");
        write_rules(&home.rules, &on());
        let hosted = home.start(today());
        let seat = hosted.handle.seat();
        let held = (actor == Actor::Trader).then(|| Decimal::from(5));
        seat.tell_open(Route::Sim, held);
        hosted
            .handle
            .set_rules_by(LockRules::default(), actor)
            .expect("valid");
        hosted.save();
        home.remove(&DAY);
        for _ in 0..2 {
            assert!(told(&home.start(today()).handle).is_some(), "{actor:?}");
        }
        assert_eq!(told(&home.start(tomorrow()).handle), None, "{actor:?}");
    }
}

/// The day file alone is lost: its rules are on the record too, and the looser ones
/// still wait.
#[test]
fn todays_rules_outlive_the_day_file() {
    let harms: [(&str, Harm); 5] = [
        ("an earlier date's", |home| {
            let mut day = store::read_day(&home.day).expect("reads").expect("there");
            day.session_date = "2025-01-02".to_owned();
            store::save_day(&home.day, &day).expect("saved");
        }),
        ("damaged", |home| home.damage(&[store::DAY_FILE])),
        ("empty", |home| {
            std::fs::write(&home.day, "").expect("written")
        }),
        ("gone", |home| home.remove(&[store::DAY_FILE])),
        ("out of reach", |home| {
            home.remove(&[store::DAY_FILE]);
            std::fs::create_dir(&home.day).expect("a folder in its place");
        }),
    ];
    for (row, harm) in harms {
        for actor in [Actor::Agent, Actor::Trader] {
            let home = traded(&profile());
            let hosted = home.start(today());
            hosted
                .handle
                .set_rules_by(LockRules::default(), actor)
                .expect("valid");
            hosted.save();
            harm(&home);
            for start in ["first", "second"] {
                let hosted = home.start(today());
                let report = hosted.handle.report();
                assert_eq!(report.rules, profile(), "{row} {actor:?} {start}");
                assert_eq!(report.next_rules, Some(LockRules::default()), "{row}");
                let bare = hosted.handle.judge(Route::Sim, Some(&flat_entry(1, None)));
                assert!(matches!(bare, Answer::Refuse(_)), "{row}: no stop");
            }
            let next = home.start(tomorrow()).handle.report();
            assert_eq!(next.rules, LockRules::default(), "{row} {actor:?}");
        }
    }
}

/// Puts a folder where the file is, which no read gets past, and answers how to put
/// the file back.
pub(super) fn hide(home: &Home, name: &str) -> impl FnOnce() {
    let (path, aside) = (home.file(name), home.file(&format!("hidden-{name}")));
    std::fs::rename(&path, &aside).expect("moved");
    std::fs::create_dir(&path).expect("a folder in its place");
    move || {
        std::fs::remove_dir(&path).expect("empty");
        std::fs::rename(&aside, &path).expect("moved back");
    }
}

/// While one file may still hold today, the day begun without it is not saved in
/// the place of the other, where the next start would take it for the whole.
#[test]
fn a_day_awaited_stays_awaited_over_restarts_and_comes_back_whole() {
    let lost: [(&str, Harm); 3] = [
        ("damaged", |home| home.damage(&[store::DAY_FILE])),
        ("empty", |home| {
            std::fs::write(&home.day, "").expect("written")
        }),
        ("gone", |home| home.remove(&[store::DAY_FILE])),
    ];
    for (row, harm) in lost {
        let home = traded(&on());
        let hosted = home.start(today());
        lose(&hosted.handle, 31, 1300);
        hosted.save();
        harm(&home);
        let back = hide(&home, store::RECORD_FILE);
        for _ in 0..3 {
            let hosted = home.start(today());
            let why = told(&hosted.handle).expect("refused");
            assert!(why.contains("does not read yet"), "{row}: {why}");
            let said = hosted.handle.report().day_unread.expect("said");
            assert!(said.contains("no loss or lock since the start is saved"));
            hosted.save_at_exit();
        }
        back();
        let report = home.start(today()).handle.report();
        assert_eq!(report.routes[0].result_points, "-1340", "{row}");
        assert_eq!(report.routes[0].rule, Some(LockRule::DailyLoss), "{row}");
    }
}

/// What happens on such a day is not saved, so a run that ends before the file reads
/// leaves the day lost: a kill switch tripped then is not forgotten.
#[test]
fn what_happened_while_the_day_was_awaited_is_not_forgotten() {
    type Act = fn(&LockHandle);
    let acts: [(&str, Act); 2] = [
        ("kill switch", |lock| lock.trip_day().expect("dated")),
        ("a loss", |lock| lose(lock, 32, 1300)),
    ];
    for (row, act) in acts {
        for reads in ["in the run", "at the next start"] {
            let home = traded(&on());
            home.remove(&[store::DAY_FILE]);
            let back = hide(&home, store::RECORD_FILE);
            let hosted = home.start(today());
            act(&hosted.handle);
            hosted.save();
            if reads == "at the next start" {
                hosted.save_at_exit();
                back();
                let next = home.start(today());
                assert!(told(&next.handle).is_some(), "{row}");
                assert!(next.handle.report().day_unread.is_some(), "{row}");
            } else {
                back();
                hosted.save_at_exit();
                let next = home.start(today());
                let answer = next.handle.judge(Route::Sim, None);
                let Answer::Refuse(why) = answer else {
                    panic!("{row}: {answer:?}")
                };
                assert_ne!(why.rule, NO_ANSWER, "{row}: its own lock again");
            }
            assert_eq!(told(&home.start(tomorrow()).handle), None, "{row}");
        }
    }
}

/// Also when both files prove to be yesterday's, with or without a record from the
/// start, and when an agent's looser rules began to wait then.
#[test]
fn a_day_begun_beside_yesterdays_files_leaves_its_events_behind() {
    type Act = fn(&LockHandle);
    let acts: [(&str, LockRules, Act); 4] = [
        ("kill switch", on(), |lock| lock.trip_day().expect("dated")),
        ("no rule on", LockRules::default(), |lock| {
            lock.trip_day().expect("dated");
        }),
        ("a loss", on(), |lock| lose(lock, 32, 1300)),
        ("an agent's rules", on(), |lock| {
            (lock.set_rules_by(LockRules::default(), Actor::Agent)).expect("waits");
        }),
    ];
    for (row, rules, act) in acts {
        for recorded in [true, false] {
            let home = traded(&rules);
            if !recorded && rules.any_on() {
                home.remove(&[store::REQUIRED_FILE]);
            }
            let back = DAY.map(|name| hide(&home, name));
            let hosted = home.start(tomorrow());
            act(&hosted.handle);
            hosted.save();
            hosted.save_at_exit();
            back.into_iter().for_each(|back| back());
            for _ in 0..2 {
                let hosted = home.start(tomorrow());
                let why = told(&hosted.handle);
                assert!(why.is_some(), "{row}, recorded {recorded}");
                hosted.save_at_exit();
            }
            let next = tomorrow().offset_days(1);
            assert_eq!(told(&home.start(next).handle), None, "{row}");
        }
    }
}

/// Moving the file that does not open brings entries back at the next session, as the
/// trader is told, though the damaged one beside it stays; not on the same day.
#[test]
fn moving_the_file_away_brings_the_next_session_back() {
    for [damaged, hidden] in [DAY, [store::RECORD_FILE, store::DAY_FILE]] {
        for required in ["kept", "gone", "damaged"] {
            for moved_on in [today(), tomorrow()] {
                let row = format!("{hidden} hidden, record {required}, {moved_on:?}");
                let home = traded(&on());
                match required {
                    "gone" => home.remove(&[store::REQUIRED_FILE]),
                    "damaged" => home.damage(&[store::REQUIRED_FILE]),
                    _ => {}
                }
                home.damage(&[damaged]);
                home.remove(&[hidden]);
                std::fs::create_dir(home.file(hidden)).expect("a folder in its place");
                let hosted = home.start(today());
                let why = told(&hosted.handle).expect("refused");
                assert!(why.contains("move that file elsewhere"), "{row}: {why}");
                hosted.save_at_exit();
                std::fs::remove_dir(home.file(hidden)).expect("empty");
                let why = told(&home.start(moved_on).handle);
                assert_eq!(why.is_some(), moved_on == today(), "{row}: {why:?}");
                assert_eq!(told(&home.start(tomorrow()).handle), None, "{row}");
            }
        }
    }
}

/// Today's rules, and that an agent's looser ones wait, are found again without the
/// day file or the mark: also when the day's record reads late, or at a later start.
#[test]
fn a_loosening_still_waits_when_the_day_comes_back_from_its_record() {
    let yesterdays: Harm = |home| {
        let mut day = store::read_day(&home.day).expect("reads").expect("there");
        day.session_date = "2025-01-02".to_owned();
        store::save_day(&home.day, &day).expect("saved");
    };
    for (row, late, restarted) in [
        ("only the mark lost", false, false),
        ("in the same run", true, false),
        ("at the next start", true, true),
    ] {
        let home = Home::new("trading-lock-required-late");
        write_rules(&home.rules, &profile());
        let first = home.start(today());
        (first.handle)
            .set_rules_by(LockRules::default(), Actor::Agent)
            .expect("waits");
        first.save();
        if late {
            yesterdays(&home);
        } else {
            home.remove(&[store::WAIT_FILE]);
        }
        let back = late.then(|| hide(&home, store::RECORD_FILE));
        let mut hosted = home.start(today());
        assert_eq!(told(&hosted.handle).is_some(), late, "{row}");
        if let Some(back) = back {
            back();
        }
        if restarted {
            hosted = home.start(today());
        } else if late {
            hosted.handle.tell(at(40), today(), ClockTime::hm(9, 40));
            read_again(&hosted);
        }
        let seat = hosted.handle.seat();
        seat.tell_open(Route::Sim, None);
        hosted.handle.tell(at(41), today(), ClockTime::hm(9, 41));
        let report = hosted.handle.report();
        assert_eq!(report.rules, profile(), "{row}");
        assert_eq!(report.next_rules, Some(LockRules::default()), "{row}");
        let bare = hosted.handle.judge(Route::Sim, Some(&flat_entry(1, None)));
        let Answer::Refuse(why) = bare else {
            panic!("{row}: {bare:?}")
        };
        assert_eq!(why.rule.id, LockRule::Stop.id(), "{row}: it answers");
    }
}

/// A rule switched on while the day files do not open is on the record at once.
#[test]
fn a_rule_switched_on_while_the_day_is_awaited_is_on_the_record() {
    let home = traded(&on());
    home.remove(&DAY);
    for file in DAY {
        std::fs::create_dir(home.file(file)).expect("a folder in its place");
    }
    let hosted = home.start(tomorrow());
    assert!(
        told(&hosted.handle)
            .expect("waits")
            .contains("does not read yet")
    );
    for (rules, line) in [
        (LockRules::default(), "\nrules = false\n"),
        (on(), "\nrules = true\n"),
    ] {
        hosted.handle.set_rules(rules).expect("valid");
        hosted.save();
        let record = std::fs::read_to_string(home.file(store::REQUIRED_FILE));
        assert!(record.expect("there").contains(line), "{line}");
    }
    home.damage(&[store::RULES_FILE, store::LAST_GOOD_FILE]);
    assert!(told(&home.start(tomorrow()).handle).is_some());
}

/// A day traded on an older build, which leaves the record behind.
#[test]
fn two_files_damaged_after_an_older_build_ran_may_be_todays() {
    let home = traded(&on());
    home.damage(&DAY);
    let why = told(&home.start(tomorrow()).handle);
    assert!(
        why.is_some(),
        "the record says only yesterday had something"
    );
}

/// A copy with no rule on, older than the record of rules that were: not the
/// trader's last ones, so nobody can put it back.
#[test]
fn a_stale_copy_does_not_switch_the_lock_off() {
    let empty: Harm = |home| {
        std::fs::write(home.file(store::LAST_GOOD_FILE), "").expect("written");
    };
    let rows: [Harm; 3] = [
        |home| write_rules(&home.file(store::LAST_GOOD_FILE), &LockRules::default()),
        empty,
        |home| home.damage(&[store::REQUIRED_FILE]),
    ];
    for (row, harm) in rows.into_iter().enumerate() {
        let home = traded(&on());
        home.damage(&[store::RULES_FILE]);
        empty(&home);
        harm(&home);
        let hosted = home.start(today());
        let why = told(&hosted.handle).expect("refused");
        let remedy = "Save the rules again in the lock settings";
        assert!(why.ends_with(remedy), "{row}: {why}");
        assert!(hosted.handle.restore_last_good(Actor::Agent).is_err());
    }
}

/// Without a lock nothing was guarded when the day was lost, so one switched on
/// after that counts from there.
#[test]
fn a_rule_switched_on_after_the_day_was_lost_does_not_refuse() {
    let home = traded(&LockRules::default());
    home.damage(&DAY);
    let hosted = home.start(today());
    hosted.handle.set_rules(on()).expect("valid");
    hosted.save();
    for lock in [&hosted, &home.start(today())] {
        assert_eq!(told(&lock.handle), None);
        assert_eq!(lock.handle.report().rules, on(), "today's");
    }
}

#[test]
fn each_way_back_gives_the_entries_back() {
    let rules_damaged: Harm = |home| home.damage(&[store::RULES_FILE]);
    type Way = fn(&Home, &store::HostedLock);
    let rows: [(&str, Harm, Way); 5] = [
        ("the last rules restored", rules_damaged, |_, hosted| {
            hosted
                .handle
                .restore_last_good(Actor::Trader)
                .expect("a copy");
        }),
        ("the rules saved again", rules_damaged, |_, hosted| {
            hosted.handle.set_rules(on()).expect("valid");
        }),
        ("every rule saved off", rules_damaged, |_, hosted| {
            hosted
                .handle
                .set_rules(LockRules::default())
                .expect("valid");
        }),
        ("the file repaired", rules_damaged, |home, hosted| {
            write_rules(&home.rules, &on());
            for minute in [40, 41] {
                assert!(told(&hosted.handle).is_some(), "read twice first");
                let time = ClockTime::hm(9, 40);
                hosted.handle.tell(at(minute), today(), time);
                read_again(hosted);
            }
        }),
        (
            "the rules saved without a copy",
            |home| home.damage(&[store::RULES_FILE, store::LAST_GOOD_FILE]),
            |_, hosted| hosted.handle.set_rules(on()).expect("valid"),
        ),
    ];
    for (row, harm, way) in rows {
        let home = traded(&on());
        harm(&home);
        let hosted = home.start(today());
        assert!(told(&hosted.handle).is_some(), "{row}");
        way(&home, &hosted);
        assert_eq!(told(&hosted.handle), None, "{row}");
        assert_eq!(hosted.handle.rules_file(), LockRulesState::Read, "{row}");
        assert_eq!(hosted.handle.report().rules, on(), "{row}: today's stand");
        hosted.save();
        assert_eq!(told(&home.start(today()).handle), None, "{row}: restarted");
    }
}

/// A day that began with no rules known: the trader's are today's at once, though
/// it has activity, but all off cannot free it; an agent replaces nothing.
#[test]
fn a_day_no_rules_were_known_on_takes_the_ones_the_trader_saves() {
    let rows = [
        ("on", on(), true, None),
        ("off, quiet", LockRules::default(), false, None),
        (
            "off, with activity",
            LockRules::default(),
            true,
            Some("Entries come back at the next session"),
        ),
    ];
    for (row, rules, active, expected) in rows {
        for restarted in [false, true] {
            let home = traded(&on());
            home.damage(&[store::RULES_FILE, store::LAST_GOOD_FILE]);
            let mut hosted = home.start(tomorrow());
            if active {
                lose(&hosted.handle, 31, 40);
                hosted.save();
            }
            if restarted {
                hosted = home.start(tomorrow());
            }
            let refused = hosted.handle.set_rules_by(on(), Actor::Agent);
            assert!(refused.is_err(), "{row}: an agent's");
            hosted.handle.set_rules(rules.clone()).expect("valid");
            hosted.save();
            for lock in [&hosted, &home.start(tomorrow())] {
                let why = told(&lock.handle);
                assert_eq!(why.is_some(), expected.is_some(), "{row}: {why:?}");
                assert!(why.unwrap_or_default().ends_with(expected.unwrap_or("")));
                assert_eq!(lock.handle.report().rules, rules, "{row}");
            }
        }
    }
}

#[test]
fn a_lock_this_build_does_not_have_stands_until_the_trader_saves_his_own() {
    let missing = "this version of Quantick does not have it";
    for active in [false, true] {
        let home = traded(&LockRules::default());
        if !active {
            home.remove(&DAY);
        }
        std::fs::write(
            home.file(store::REQUIRED_FILE),
            "version = 99\nlock = \"another\"\nrules = false\nlater = 1\n[day_rules]\nlater = 1\n",
        )
        .expect("written");
        for _ in 0..2 {
            let why = told(&home.start(today()).handle).expect("refused");
            assert!(why.contains(missing), "{why}");
        }
        let hosted = home.start(today());
        (hosted.handle)
            .set_rules_by(on(), Actor::Agent)
            .expect("valid");
        assert!(told(&hosted.handle).is_some(), "an agent's does not");
        hosted.handle.set_rules(on()).expect("valid");
        hosted.save();
        for lock in [&hosted, &home.start(today())] {
            assert_eq!(told(&lock.handle).is_some(), active, "until tomorrow");
        }
        assert_eq!(told(&home.start(tomorrow()).handle), None);
    }
}

#[test]
fn a_lock_that_fails_refuses_only_while_it_should_be_on() {
    for (gate, words) in failing() {
        let gate = Rc::new(gate);
        let home = traded(&on());
        let hosted = home.start(today());
        hosted.handle.answer_by(gate.clone());
        for _ in 0..2 {
            let why = told(&hosted.handle).expect("refused");
            assert!(why.contains(words), "{why}");
        }
        assert_eq!(hosted.handle.report().routes[0].why, told(&hosted.handle));
        // Switched off, it is on until the day with activity ends.
        hosted.handle.set_rules(LockRules::default()).expect("off");
        hosted.save();
        assert!(told(&hosted.handle).is_some(), "{words}: today");
        assert!(home.file(store::REQUIRED_FILE).exists());
        hosted
            .handle
            .tell(at(1440), tomorrow(), ClockTime::hm(9, 0));
        hosted.save();
        assert_eq!(told(&hosted.handle), None, "{words}: tomorrow");
        assert!(!home.file(store::REQUIRED_FILE).exists());

        let never = traded(&LockRules::default()).start(today());
        never.handle.answer_by(gate);
        assert_eq!(told(&never.handle), None, "{words}: never on");
        assert!(!never.handle.files_fault(), "{words}: nothing said");
    }
}

/// No lock lifts the kill switch, one that answers `pass` included.
#[test]
fn a_kill_switch_tripped_refuses_whatever_the_lock_says() {
    let home = traded(&LockRules::default());
    let hosted = home.start(today());
    hosted.handle.trip_day().expect("dated");
    hosted.save();
    for (gate, _) in failing() {
        hosted.handle.answer_by(Rc::new(gate));
        let answer = hosted.handle.judge(Route::Sim, None);
        let Answer::Refuse(why) = answer else {
            panic!("{answer:?}")
        };
        assert!(why.sentence.starts_with("kill switch tripped"), "{why:?}");
        let said = hosted.handle.report().routes[0].why.clone();
        assert_eq!(said, Some(why.sentence), "the report says the same");
    }
    home.remove(&DAY);
    assert!(told(&home.start(today()).handle).is_some(), "files lost");
}

#[test]
fn a_record_the_disk_refuses_is_said_and_written_with_the_next_change() {
    let home = Home::new("trading-lock-required-refused");
    write_rules(&home.rules, &on());
    let path = home.file(store::REQUIRED_FILE);
    let staged = refuse_writes(&path);
    let hosted = home.start(today());
    let said = hosted.handle.report().not_saved.day.expect("said");
    assert!(said.contains(store::REQUIRED_FILE), "{said}");
    assert_eq!(told(&hosted.handle), None, "it answers");
    std::fs::remove_dir_all(staged).expect("writes go again");
    hosted.save();
    assert!(!path.exists(), "not asked every frame");
    lose(&hosted.handle, 31, 40);
    hosted.save();
    assert!(path.exists());
    assert_eq!(hosted.handle.report().not_saved, NotSaved::default());
}
