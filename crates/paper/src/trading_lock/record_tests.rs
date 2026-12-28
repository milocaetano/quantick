//! The day's own record beside the day file: whichever of the two holds a
//! lock, it stands, and the window says why when they do not say the same.

use super::rules_file_tests::{DAMAGED, Home, write_rules};
use super::*;

/// SIM's own ledger, and one asset on REAL.
const SIM: RouteAsset<'static> = RouteAsset {
    route: Route::Sim,
    asset: "",
};
const REAL: RouteAsset<'static> = RouteAsset {
    route: Route::Real,
    asset: "WIN",
};

fn record_of(home: &Home) -> std::path::PathBuf {
    home.day.with_file_name(store::RECORD_FILE)
}

fn shut(lock: &LockHandle, at: RouteAsset<'_>) -> bool {
    matches!(lock.judge(at, None), Answer::Refuse(_))
}

/// The day an older build finds: it reads the day file alone.
fn older_build(home: &Home, minutes: i64) -> LockHandle {
    let day = store::read_day(&home.day).expect("an older build reads it");
    let lock = LockHandle::new(TradingLock::new(store::load_rules(&home.rules), day));
    lock.tell(at(minutes), today(), ClockTime::hm(9, 0));
    lock
}

type Act = fn(&LockHandle);

/// Everything that can shut REAL for the day, or pause it.
const LOCKS: [(&str, Act); 7] = [
    ("day limit", |lock| {
        lock.record_close(REAL, &closed(at(0), 1, -1300));
    }),
    ("kill switch", |lock| lock.trip_day().expect("dated")),
    ("trader's lock", |lock| lock.lock_now(REAL).expect("dated")),
    ("auto-flatten", |lock| {
        let seat = lock.seat();
        seat.tell_open(REAL, Some(Decimal::from(-1300)));
        lock.check_flatten(REAL).expect("fires");
    }),
    ("cutoff", |lock| {
        lock.record_close(REAL, &closed(at(0), 1, -10));
        lock.tell(at(2), today(), ClockTime::hm(12, 0));
    }),
    ("pause", |lock| {
        lock.record_close(REAL, &closed(at(0), 1, -10));
        lock.record_close(REAL, &closed(at(1), 1, -10));
    }),
    ("trader's pause", |lock| {
        lock.pause_now(REAL, 15).expect("dated");
    }),
];

/// What the trader paused refuses with every rule off and in warn mode, stands
/// after a restart, also from the record alone, and never shortens a pause.
#[test]
fn a_pause_of_the_traders_own_refuses_in_warn_mode_and_ends_as_it_said() {
    let word = |lock: &LockHandle| match lock.judge(REAL, None) {
        Answer::Refuse(why) => why.sentence,
        other => format!("{other:?}"),
    };
    let home = Home::new("day-record-asked-pause");
    let rules = LockRules {
        mode: LockMode::Warn,
        ..LockRules::default()
    };
    write_rules(&home.rules, &rules);
    let hosted = home.open();
    hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    hosted.handle.pause_now(REAL, 15).expect("dated");
    hosted.handle.pause_now(REAL, 5).expect("a shorter one");
    hosted.save();
    std::fs::remove_file(&home.day).expect("saved");
    let hosted = home.open();
    hosted.handle.tell(at(5), today(), ClockTime::hm(9, 5));
    assert_eq!(
        word(&hosted.handle),
        "you paused entries here: 10m 00s left"
    );
    assert_eq!(hosted.handle.judge(SIM, None), Answer::Pass, "only there");
    hosted.handle.tell(at(15), today(), ClockTime::hm(9, 15));
    assert_eq!(hosted.handle.judge(REAL, None), Answer::Pass, "over");
}

/// Of the trader's pause and a losing run's, the one that ends last is said, and
/// a limit that only warns does not hide the pause.
#[test]
fn the_pause_that_ends_last_is_said_and_no_warning_stands_before_it() {
    let lost = |mode, losses: i64, minutes| {
        let mut rules = every_rule();
        rules.mode = mode;
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(at(0), today(), ClockTime::hm(9, 0));
        lock.pause_now(REAL, minutes).expect("dated");
        for number in 0..losses {
            lock.record_close(REAL, &closed(at(number), 1, -10));
        }
        if losses == 0 {
            lock.record_close(REAL, &closed(at(0), 1, -1300));
        }
        lock.judge(REAL, None)
    };
    let Answer::Refuse(longer) = lost(LockMode::Refuse, 2, 1) else {
        panic!("refused");
    };
    assert!(longer.sentence.contains("losing closes"), "{longer:?}");
    for (mode, losses, minutes) in [
        (LockMode::Refuse, 2, 240),
        (LockMode::Warn, 2, 1),
        (LockMode::Warn, 0, 1),
    ] {
        let Answer::Refuse(own) = lost(mode, losses, minutes) else {
            panic!("{mode:?} {losses} {minutes}");
        };
        assert!(own.sentence.contains("you paused"), "{own:?}");
    }
    let Answer::Refuse(day) = lost(LockMode::Refuse, 0, 240) else {
        panic!("refused");
    };
    assert!(day.sentence.contains("day loss"), "{day:?}");
}

fn every_rule() -> LockRules {
    let mut rules = profile();
    rules.daily_loss.limit_points = Decimal::from(1200);
    rules.cutoff.enabled = true;
    rules
}

/// What became of the file that lost the lock.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lost {
    /// The crash between the two writes, or a write refused.
    Older,
    Missing,
    Damaged,
    OutOfReach,
}

#[test]
fn a_lock_only_one_file_holds_stands_and_is_said() {
    for (name, act) in LOCKS {
        for lost in [Lost::Older, Lost::Missing, Lost::Damaged, Lost::OutOfReach] {
            for record_lost in [true, false] {
                let row = format!("{name}, {lost:?}, record lost: {record_lost}");
                let home = Home::new("day-record-locks");
                write_rules(&home.rules, &every_rule());
                let hosted = home.open();
                hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
                hosted.save();
                let file = if record_lost {
                    record_of(&home)
                } else {
                    home.day.clone()
                };
                let older = std::fs::read(&file).expect("saved");
                act(&hosted.handle);
                hosted.save();
                assert!(shut(&older_build(&home, 3), REAL), "{row}: an older build");
                std::fs::remove_file(&file).expect("saved");
                match lost {
                    Lost::Older => std::fs::write(&file, older).expect("older"),
                    Lost::Missing => {}
                    Lost::Damaged => std::fs::write(&file, DAMAGED).expect("damaged"),
                    Lost::OutOfReach => std::fs::create_dir(&file).expect("a folder"),
                }

                let hosted = home.open();
                for minutes in [3, 4] {
                    (hosted.handle).tell(at(minutes), today(), ClockTime::hm(9, 3));
                    assert!(shut(&hosted.handle, REAL), "{row}");
                    assert_eq!(shut(&hosted.handle, SIM), name == "kill switch", "{row}");
                    let report = hosted.handle.report();
                    let quiet = lost == Lost::Missing && record_lost;
                    assert_eq!(report.day_disagreement.is_none(), quiet, "{row}");
                    assert_eq!(hosted.handle.files_fault(), !quiet, "{row}");
                    assert_eq!(report.day_unread, None, "{row}: the other file read");
                    if let Some(read) = hosted.day_to_read() {
                        hosted.join_day(read.read());
                    }
                    hosted.save();
                }
                if lost != Lost::OutOfReach {
                    assert!(shut(&older_build(&home, 5), REAL), "{row}: older, after");
                }
                let again = home.open();
                again.handle.tell(at(5), today(), ClockTime::hm(9, 5));
                assert!(shut(&again.handle, REAL), "{row}: a second restart");
                if matches!(lost, Lost::Older | Lost::Damaged) {
                    assert!(!again.handle.files_fault(), "{row}: they agree again");
                }
            }
        }
    }
}

/// New build, older build, new build on the same files: the lock taken by
/// either stands, and so does each route's own day.
#[test]
fn an_older_build_between_two_runs_loses_no_lock() {
    for (name, act) in LOCKS {
        for by_older in [true, false] {
            let row = format!("{name}, taken by the older build: {by_older}");
            let home = Home::new("day-record-older-build");
            write_rules(&home.rules, &every_rule());
            let hosted = home.open();
            hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
            hosted.handle.record_close(SIM, &closed(at(0), 1, 40));
            if !by_older {
                act(&hosted.handle);
            }
            hosted.save();

            let older = older_build(&home, 0);
            if by_older {
                act(&older);
                let day = older.take_changed().expect("a change");
                store::save_day(&home.day, &day).expect("saved");
            }
            assert!(shut(&older, REAL), "{row}");

            let hosted = home.open();
            hosted.handle.tell(at(3), today(), ClockTime::hm(9, 3));
            assert!(shut(&hosted.handle, REAL), "{row}");
            let said = hosted.handle.report().day_disagreement.is_some();
            assert_eq!(said, by_older, "{row}");
            hosted.save();
            assert!(shut(&older_build(&home, 4), REAL), "{row}: older again");
        }
    }
}

/// The first start of a build that keeps the record, in the middle of a day.
#[test]
fn a_day_without_a_record_answers_as_before_and_says_nothing() {
    let home = Home::new("day-record-first");
    write_rules(&home.rules, &every_rule());
    let mut before = TradingLock::new(every_rule(), None);
    before.tell(at(0), today(), ClockTime::hm(9, 0));
    before.record_close(REAL, &closed(at(0), 1, -300));
    store::save_day(&home.day, &before.take_changed().expect("a day")).expect("saved");
    let hosted = home.open();
    assert_eq!(hosted.handle.report(), older_build(&home, 0).report());
    assert!(!hosted.handle.files_fault());
    assert!(home.open().day_to_read().is_none());
}

/// Rules loosened for tomorrow do not turn the lock into a warning when only
/// the record is left to say it refused.
#[test]
fn a_lock_that_refused_still_refuses_under_rules_that_only_warn() {
    let home = Home::new("day-record-warn");
    write_rules(&home.rules, &every_rule());
    let hosted = home.open();
    hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    (hosted.handle).record_close(REAL, &closed(at(0), 1, -1300));
    let mut warns = every_rule();
    warns.mode = LockMode::Warn;
    warns.assets.insert("WIN".to_owned(), warns.clone());
    hosted.handle.set_rules(warns).expect("for tomorrow");
    hosted.save();
    std::fs::remove_file(&home.day).expect("saved");
    // It keeps today's rules too.
    std::fs::remove_file(home.day.with_file_name(store::REQUIRED_FILE)).expect("saved");
    let hosted = home.open();
    hosted.handle.tell(at(1), today(), ClockTime::hm(9, 1));
    assert!(shut(&hosted.handle, REAL));
    assert_eq!(hosted.handle.mode(""), LockMode::Warn, "SIM is not touched");
    hosted.save();
    let hosted = home.open();
    hosted.handle.tell(at(2), today(), ClockTime::hm(9, 2));
    assert!(shut(&hosted.handle, REAL), "a second restart");
    hosted.handle.tell(at(900), tomorrow(), ClockTime::hm(9, 0));
    assert_eq!(hosted.handle.mode("WIN"), LockMode::Warn, "tomorrow's");
}

/// A lock an older build took is as safe as one of this build's: the record
/// is written though nothing else happens, and says the lock refused.
#[test]
fn a_lock_an_older_build_took_outlives_its_day_file() {
    for (name, act) in LOCKS {
        for (closes_since, warns, stale) in [
            (false, false, false),
            (false, true, false),
            (true, true, false),
            (false, false, true),
            (false, true, true),
        ] {
            let row = format!(
                "{name}, a close since: {closes_since}, warns: {warns}, \
                 yesterday's record: {stale}"
            );
            let home = Home::new("day-record-older-lock");
            write_rules(&home.rules, &every_rule());
            if stale {
                let mut yesterday = KeptDay::new("2000-01-03".to_owned());
                yesterday.points("sim", Decimal::from(-10), 1, ClockTime::hm(9, 0));
                let text = yesterday.to_text().expect("text");
                std::fs::write(record_of(&home), text).expect("yesterday's");
            }
            let older = older_build(&home, 0);
            act(&older);
            let day = older.take_changed().expect("a change");
            store::save_day(&home.day, &day).expect("saved");
            let hosted = home.open();
            if closes_since {
                hosted.handle.tell(at(1), today(), ClockTime::hm(9, 1));
                (hosted.handle).record_close(SIM, &closed(at(1), 1, -10));
            }
            hosted.save_at_exit();
            let mut rules = every_rule();
            if warns {
                rules.mode = LockMode::Warn;
            }
            write_rules(&home.rules, &rules);
            std::fs::remove_file(&home.day).expect("saved");
            for minutes in [2, 3] {
                let hosted = home.open();
                hosted
                    .handle
                    .tell(at(minutes), today(), ClockTime::hm(9, 2));
                assert!(shut(&hosted.handle, REAL), "{row}");
                hosted.save_at_exit();
            }
        }
    }
}

#[test]
fn the_record_keeps_each_close_and_since_when_and_why_a_route_is_locked() {
    let home = Home::new("day-record-facts");
    write_rules(&home.rules, &every_rule());
    let hosted = home.open();
    let tell = |hosted: &store::HostedLock, minutes: i64| {
        let time = ClockTime::hm(9, u16::try_from(minutes).expect("small"));
        (hosted.handle).tell(at(minutes), today(), time);
    };
    tell(&hosted, 1);
    (hosted.handle).record_close(REAL, &closed(at(0), 1, 200));
    tell(&hosted, 7);
    (hosted.handle).record_unattributed(REAL, Decimal::from(-1500));
    tell(&hosted, 8);
    hosted.handle.lock_now(REAL).expect("dated");
    hosted.handle.trip_day().expect("dated");
    hosted.save();
    let hosted = home.open();
    tell(&hosted, 9);
    let lock = hosted.handle.0.borrow();
    let day = lock.kept_day().expect("a day");
    let closes = day.closes(REAL).expect("all of them");
    let closes: Vec<_> = closes
        .iter()
        .map(|close| {
            let stood = close.stood.expect("kept");
            let [from, until] = [stood.from, stood.until].map(|time| time.to_string());
            let points = [close.points, stood.position].map(fmt);
            (close.at_ms, points, from, until)
        })
        .collect();
    let row = |minutes, points: [&str; 2], from: &str, until: &str| {
        (
            at(minutes),
            points.map(str::to_owned),
            from.to_owned(),
            until.to_owned(),
        )
    };
    // Points of no position leave the last position's result as it was.
    let expected = [
        row(1, ["200", "200"], "09:01", "09:07"),
        row(7, ["-1500", "200"], "09:07", "09:09"),
    ];
    assert_eq!(closes, expected);
    assert_eq!(day.closes(SIM), Some(&[][..]), "none, and that is known");
    let held = day.held(REAL).expect("locked");
    assert_eq!(held.since_ms, at(7), "the first lock");
    assert!(held.why.contains("day loss -1300"), "{}", held.why);
    assert_eq!(day.killed_ms(), Some(at(8)));

    let record = record_of(&home);
    let text = std::fs::read_to_string(&record).expect("saved");
    let mut table: toml::Table = text.parse().expect("it reads");
    let closes = &mut table["day"]["routes"]["real:WIN"]["closes"];
    for close in closes.as_array_mut().expect("a list") {
        close.as_table_mut().expect("a close").remove("stood");
    }
    let older = KeptDay::from_text(&table.to_string()).expect("it still reads");
    assert_eq!(older.closes(REAL), None, "kept without how each stood");

    std::fs::remove_file(record).expect("saved");
    let older = home.open();
    let lock = older.handle.0.borrow();
    let day = lock.kept_day().expect("a day");
    assert_eq!(day.closes(REAL), None, "an older build kept no list");
}

/// The record out of reach at the start: said, never written over, and once
/// it reads it adds what it holds and nothing false.
#[test]
fn a_record_that_reads_late_joins_the_day() {
    let home = Home::new("day-record-late");
    write_rules(&home.rules, &every_rule());
    let hosted = home.open();
    hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    (hosted.handle).record_close(REAL, &closed(at(0), 1, -300));
    hosted.save();
    let (record, aside) = (record_of(&home), home.day.with_extension("hidden"));
    std::fs::rename(&record, &aside).expect("moved");
    std::fs::create_dir(&record).expect("a folder in its place");

    let hosted = home.open();
    hosted.handle.tell(at(1), today(), ClockTime::hm(9, 1));
    (hosted.handle).record_close(REAL, &closed(at(1), 1, 500));
    hosted.handle.lock_now(SIM).expect_err("names no asset");
    hosted.handle.lock_now(REAL).expect("dated");
    let said = hosted.handle.report().day_disagreement.expect("said");
    assert!(said.starts_with(&record.display().to_string()), "{said}");
    hosted.save();
    assert!(hosted.handle.report().not_saved.day.is_none(), "it waits");
    std::fs::remove_dir(&record).expect("nothing was written there");
    std::fs::rename(&aside, &record).expect("moved back");
    hosted.join_day(hosted.day_to_read().expect("due").read());

    let report = hosted.handle.report();
    assert_eq!(report.day_disagreement, None, "they agree");
    let row = (report.routes.iter()).find(|row| row.route == "real");
    assert_eq!(row.expect("traded").result_points, "200");
    hosted.save();
    let again = home.open();
    assert!(!again.handle.files_fault());
    let lock = again.handle.0.borrow();
    let day = lock.kept_day().expect("a day");
    assert_eq!(day.closes(REAL).map(<[_]>::len), Some(2));
}

/// Until when a close stood reaches the record as the clock is set back or the
/// app closes, never minute by minute.
#[test]
fn until_when_a_close_stood_is_saved_as_the_clock_goes_back_and_at_exit() {
    for at_exit in [false, true] {
        let home = Home::new("day-record-stood");
        let hosted = home.open();
        hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
        (hosted.handle).record_close(REAL, &closed(at(0), 1, -100));
        hosted.save();
        let files =
            || [&home.day, &record_of(&home)].map(|path| std::fs::read(path).expect("read"));
        let before = files();
        hosted.handle.tell(at(1), today(), ClockTime::hm(12, 10));
        hosted.save();
        assert_eq!(files(), before, "nothing happened");
        if at_exit {
            hosted.save_at_exit();
        } else {
            hosted.handle.tell(at(2), today(), ClockTime::hm(11, 10));
            hosted.save();
        }
        assert_eq!(files()[0], before[0], "the day file has no place for it");
        let again = home.open();
        assert!(!again.handle.files_fault(), "the two agree");
        let lock = again.handle.0.borrow();
        let closes = lock.kept_day().expect("a day").closes(REAL).expect("all");
        let until = closes[0].stood.expect("kept").until;
        assert_eq!(until, ClockTime::hm(12, 10), "at exit: {at_exit}");
    }
}

/// Two windows on the same files: one where nothing happened since it opened
/// never takes a lock the other saved off the day.
#[test]
fn an_idle_window_frees_nothing_another_one_locked() {
    let home = Home::new("day-record-two");
    write_rules(&home.rules, &every_rule());
    let acting = home.open();
    acting.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    (acting.handle).record_close(REAL, &closed(at(0), 1, 10));
    acting.save();
    let idle = home.open();
    idle.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    (acting.handle).record_close(REAL, &closed(at(1), 1, -5000));
    acting.save();
    assert!(shut(&acting.handle, REAL));

    idle.handle.tell(at(1), today(), ClockTime::hm(9, 10));
    idle.save();
    idle.handle.tell(at(2), today(), ClockTime::hm(9, 5));
    idle.save();
    idle.save_at_exit();
    let again = home.open();
    again.handle.tell(at(3), today(), ClockTime::hm(9, 11));
    assert!(shut(&again.handle, REAL), "the day file still holds it");
}

/// A record awaited while the clock passes noon and is set back: its close
/// stood until the latest time told, not until the next close.
#[test]
fn a_record_that_reads_late_stood_until_the_latest_time_told() {
    let home = Home::new("day-record-late-clock");
    let hosted = home.open();
    hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    (hosted.handle).record_close(REAL, &closed(at(0), 1, -100));
    hosted.save();
    let (record, aside) = (record_of(&home), home.day.with_extension("hidden"));
    std::fs::rename(&record, &aside).expect("saved");
    std::fs::create_dir_all(&record).expect("a folder never reads as a file");

    let hosted = home.open();
    hosted.handle.tell(at(1), today(), ClockTime::hm(12, 10));
    hosted.handle.tell(at(2), today(), ClockTime::hm(11, 10));
    (hosted.handle).record_close(REAL, &closed(at(1), 1, 300));
    hosted.handle.tell(at(3), today(), ClockTime::hm(12, 40));
    hosted.handle.tell(at(4), today(), ClockTime::hm(11, 40));
    std::fs::remove_dir(&record).expect("empty");
    std::fs::rename(&aside, &record).expect("moved back");
    hosted.join_day(hosted.day_to_read().expect("due").read());

    let lock = hosted.handle.0.borrow();
    let closes = (lock.kept_day().expect("a day").closes(REAL)).expect("all of them");
    let until = |close: &crate::kept_day::DayClose| close.stood.expect("kept").until;
    let until: Vec<_> = closes.iter().map(until).collect();
    assert_eq!(until, [ClockTime::hm(12, 10), ClockTime::hm(12, 40)]);
}

#[test]
fn a_damaged_record_is_kept_aside_and_written_again() {
    let home = Home::new("day-record-damaged");
    let hosted = home.open();
    hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    hosted.handle.lock_now(REAL).expect("dated");
    hosted.save();
    for damaged in [DAMAGED, "", "version = 99\n[day]\nsession_date = \"\"\n"] {
        std::fs::write(record_of(&home), damaged).expect("damaged");
        let hosted = home.open();
        hosted.handle.tell(at(1), today(), ClockTime::hm(9, 1));
        assert!(shut(&hosted.handle, REAL));
        hosted.save();
        let left = std::fs::read_to_string(record_of(&home)).expect("still there");
        assert_eq!(left, damaged, "nothing goes over it yet");
        hosted.join_day(hosted.day_to_read().expect("due").read());
        hosted.save();
        assert!(store::read_record(&record_of(&home)).is_ok(), "{damaged:?}");
        let said = hosted.handle.report().day_disagreement.expect("said");
        assert!(said.ends_with("a copy was kept beside it"), "{said}");
        assert!(!home.open().handle.files_fault());
    }
}

/// Neither file's yesterday reaches today, and a day file that does not read
/// may still be today's though the record is not.
#[test]
fn a_new_date_starts_free_and_a_file_still_awaited_may_be_its_own() {
    let home = Home::new("day-record-dates");
    write_rules(&home.rules, &every_rule());
    let hosted = home.open();
    hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    hosted.handle.lock_now(REAL).expect("dated");
    hosted.handle.trip_day().expect("dated");
    hosted.save();
    let yesterdays = std::fs::read(record_of(&home)).expect("saved");
    for missing in [None, Some(record_of(&home)), Some(home.day.clone())] {
        if let Some(file) = &missing {
            std::fs::remove_file(file).expect("saved");
        }
        let next = home.open();
        (next.handle).tell(at(900), tomorrow(), ClockTime::hm(0, 0));
        assert!(!shut(&next.handle, REAL), "{missing:?}");
        assert!(!next.handle.files_fault(), "{missing:?}");
        if missing.is_none() {
            continue;
        }
        std::fs::write(record_of(&home), &yesterdays).expect("put back");
    }

    let mut lock = TradingLock::new(every_rule(), None);
    lock.tell(at(900), tomorrow(), ClockTime::hm(9, 0));
    lock.lock_now(REAL).expect("dated");
    let locked = lock.take_changed().expect("a day");
    std::fs::create_dir(&home.day).expect("out of reach");
    let hosted = home.open();
    (hosted.handle).tell(at(901), tomorrow(), ClockTime::hm(9, 1));
    let unread = hosted.handle.report().day_unread.expect("said");
    assert!(unread.contains("tries again"), "{unread}");
    std::fs::remove_dir(&home.day).expect("nothing was written there");
    store::save_day(&home.day, &locked).expect("back");
    hosted.join_day(hosted.day_to_read().expect("due").read());
    assert!(shut(&hosted.handle, REAL));
    assert!(!hosted.handle.files_fault());
}

/// The day file missed the first write of a new date, then the date went back
/// (another timezone): the locked day it holds is today's again.
#[test]
fn a_record_of_a_later_date_does_not_free_the_day_the_clock_goes_back_to() {
    let home = Home::new("day-record-later");
    write_rules(&home.rules, &every_rule());
    let hosted = home.open();
    hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    hosted.handle.lock_now(REAL).expect("dated");
    hosted.save();
    let locked = std::fs::read(&home.day).expect("saved");
    hosted.handle.tell(at(900), tomorrow(), ClockTime::hm(0, 0));
    hosted.save();
    std::fs::write(&home.day, locked).expect("the day file as it was");
    for (date, stands) in [(today(), true), (tomorrow(), false)] {
        let hosted = home.open();
        hosted.save();
        hosted.handle.tell(at(901), date, ClockTime::hm(0, 1));
        assert_eq!(shut(&hosted.handle, REAL), stands, "{}", date.iso());
        assert!(hosted.handle.report().day_disagreement.is_some());
    }
}

/// A record damaged yesterday leaves today known: the day file went first.
#[test]
fn a_damaged_record_beside_yesterdays_day_file_hides_nothing_of_today() {
    let home = Home::new("day-record-yesterday");
    let hosted = home.open();
    hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    hosted.save();
    std::fs::write(record_of(&home), DAMAGED).expect("damaged");
    let hosted = home.open();
    hosted.handle.tell(at(900), tomorrow(), ClockTime::hm(9, 0));
    let report = hosted.handle.report();
    assert_eq!(report.day_unread, None);
    assert!(report.day_disagreement.is_some());
}

/// Neither file continues the other: an older build began the day file anew
/// after the record's morning. The longer losing run stands, so the next loss
/// pauses as it does on the day file alone.
#[test]
fn files_that_do_not_follow_each_other_keep_the_longer_losing_run() {
    let home = Home::new("day-record-apart");
    let mut rules = only(LockRule::Pause);
    rules.pause.after_losses = 3;
    write_rules(&home.rules, &rules);
    let hosted = home.open();
    hosted.handle.tell(at(0), today(), ClockTime::hm(9, 0));
    for (minutes, points) in [(0, -500), (1, 700)] {
        (hosted.handle).record_close(REAL, &closed(at(minutes), 1, points));
    }
    hosted.save();
    std::fs::remove_file(&home.day).expect("lost");
    let older = older_build(&home, 2);
    for minutes in [2, 3] {
        older.record_close(REAL, &closed(at(minutes), 1, -10));
    }
    store::save_day(&home.day, &older.take_changed().expect("a change")).expect("saved");
    let hosted = home.open();
    hosted.handle.tell(at(4), today(), ClockTime::hm(9, 4));
    (hosted.handle).record_close(REAL, &closed(at(4), 1, -10));
    assert!(shut(&hosted.handle, REAL));
}

/// Random days on two routes, restarted at random. With both files whole
/// every answer is the one a day file alone gives; with the record a write
/// behind, as after a crash, nothing it refused is let through.
#[test]
fn random_days_answer_as_the_day_file_alone_and_a_crash_frees_nothing() {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut pick = |most: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % most
    };
    for round in 0..12 {
        let homes = ["day-record-both", "day-record-alone", "day-record-crash"].map(Home::new);
        let mut rules = every_rule();
        rules.daily_loss.basis =
            [LossBasis::Net, LossBasis::Gross, LossBasis::Peak][round as usize % 3];
        rules.cutoff.at = ClockTime::hm(10, 30);
        if pick(3) == 0 {
            rules.mode = LockMode::Warn;
        }
        homes
            .iter()
            .for_each(|home| write_rules(&home.rules, &rules));
        let mut hosted = homes.each_ref().map(Home::open);
        let mut behind = None;
        for step in 0..40_i64 {
            let (act, points) = (pick(12), 700 - i64::try_from(pick(1200)).expect("small"));
            let on = if pick(2) == 0 { REAL } else { SIM };
            let minutes = u16::try_from(step * 4).expect("small");
            let restart = pick(5) == 0;
            for (index, lock) in hosted.iter_mut().enumerate() {
                let time = ClockTime::hm(9 + minutes / 60, minutes);
                lock.handle.tell(at(step * 4), today(), time);
                match act {
                    0 if on == REAL => lock.handle.lock_now(REAL).expect("dated"),
                    1 if points > 500 => lock.handle.trip_day().expect("dated"),
                    2 => (lock.handle).record_unattributed(on, Decimal::from(points)),
                    _ => (lock.handle).record_close(on, &closed(at(step), 1, points)),
                }
                let record = record_of(&homes[index]);
                let before = std::fs::read(&record).ok();
                lock.save();
                if index == 2 {
                    behind = before;
                }
                if restart {
                    match (index, &behind) {
                        (0, _) => {}
                        (2, Some(behind)) => std::fs::write(&record, behind).expect("behind"),
                        // Not there when nothing changed since the last one.
                        _ => drop(std::fs::remove_file(&record)),
                    }
                    *lock = homes[index].open();
                    lock.handle.tell(at(step * 4), today(), time);
                }
            }
            let [both, alone, crashed] = &hosted;
            assert_eq!(
                both.handle.report(),
                alone.handle.report(),
                "{round} {step}"
            );
            let day = |home: &Home| std::fs::read_to_string(&home.day).expect("saved");
            assert_eq!(
                day(&homes[0]),
                day(&homes[1]),
                "{round} {step}: the day file"
            );
            for route in [SIM, REAL] {
                let refused = shut(&both.handle, route);
                assert!(!refused || shut(&crashed.handle, route), "{round} {step}");
            }
        }
    }
}
