//! A day file that is there but does not read: said, never written over
//! while it may still read, and joined with what was counted since. No
//! record stands beside it, as an older build leaves it (`record_tests.rs`).

use super::*;

/// The rules' folder with a day saved after `before`, its file then out of
/// reach: a folder holds its name, which no read or write gets past.
struct Hidden {
    home: Home,
    aside: std::path::PathBuf,
}

impl Hidden {
    fn new(name: &str, rules: &LockRules, before: impl FnOnce(&LockHandle)) -> Self {
        let home = Home::new(name);
        write_rules(&home.rules, rules);
        let first = home.open();
        first.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
        before(&first.handle);
        first.save();
        std::fs::remove_file(home.day.with_file_name(store::RECORD_FILE)).expect("saved");
        let aside = home.day.with_extension("hidden");
        std::fs::rename(&home.day, &aside).expect("moved");
        std::fs::create_dir(&home.day).expect("a folder in its place");
        Self { home, aside }
    }

    /// The lock reopened while the file is out of reach.
    fn open(&self) -> store::HostedLock {
        let hosted = self.home.open();
        hosted.handle.tell(at(10), today(), ClockTime::hm(9, 10));
        hosted
    }

    fn back(&self) {
        std::fs::remove_dir(&self.home.day).expect("nothing was written there");
        std::fs::rename(&self.aside, &self.home.day).expect("moved back");
    }
}

pub(super) fn read_again(hosted: &store::HostedLock) {
    let retry = hosted.day_to_read().expect("due");
    hosted.join_day(retry.read());
}

pub(super) fn lose(lock: &LockHandle, opened: i64, points: i64) {
    lock.record_close(Route::Sim, &closed(at(opened), 1, -points));
}

fn refused(lock: &LockHandle) -> bool {
    matches!(
        lock.judge(Route::Sim, Some(&flat_entry(1, Some(100)))),
        Answer::Refuse(_)
    )
}

/// The day that reads late ends as the one that read at the start: the same
/// losses, run, pause and lock, a position closed in parts over the restart
/// counted once.
#[test]
fn a_day_that_reads_late_counts_what_happened_since_as_if_it_had_read_at_the_start() {
    let before = |lock: &LockHandle| {
        lose(lock, 0, 300);
        lose(lock, 5, 100);
    };
    let rules = loss_on(LossBasis::Net, 1000);
    let mut pausing = profile();
    pausing.pause.after_losses = 3;
    for (row, rules, points) in [
        ("under the limit", rules.clone(), 200),
        ("over it only together", rules, 700),
        ("a run over the restart", pausing, 50),
    ] {
        let hidden = Hidden::new("trading-lock-day-late", &rules, before);
        let late = hidden.open();
        let unread = late.handle.report().day_unread.expect("said");
        let path = hidden.home.day.display().to_string();
        assert!(unread.starts_with(&path), "{row}: {unread}");
        assert!(late.handle.files_fault(), "{row}");
        assert!(refused(&late.handle), "{row}: entries wait for it");

        let read = store::HostedLock::open(hidden.home.rules.clone(), hidden.aside.clone());
        read.handle.tell(at(10), today(), ClockTime::hm(9, 10));
        for lock in [&late.handle, &read.handle] {
            lose(lock, 5, 40);
            lose(lock, 11, points);
            lock.record_unattributed(Route::Sim, Decimal::from(-10));
            lock.tell(at(12), today(), ClockTime::hm(9, 12));
        }
        late.save();
        read_again(&late);
        assert!(late.handle.report().day_unread.is_some(), "{row}: still");
        hidden.back();
        late.handle.tell(at(13), today(), ClockTime::hm(9, 13));
        read.handle.tell(at(13), today(), ClockTime::hm(9, 13));
        read_again(&late);

        assert_eq!(late.handle.report(), read.handle.report(), "{row}");
        assert!(late.day_to_read().is_none(), "{row}: read once");
        late.save();
        let restarted = hidden.home.open();
        restarted.handle.tell(at(13), today(), ClockTime::hm(9, 13));
        assert_eq!(restarted.handle.report(), read.handle.report(), "{row}");
    }
}

#[test]
fn every_lock_of_either_day_stands_after_they_are_joined() {
    type Act = fn(&LockHandle);
    let nothing: Act = |_| {};
    let sim = RouteAsset {
        route: Route::Sim,
        asset: "WIN",
    };
    let locks: [(&str, Act); 4] = [
        ("day limit", |lock| lose(lock, 0, 1300)),
        ("kill switch", |lock| lock.trip_day().expect("dated")),
        ("trader's lock", |lock| {
            let at = RouteAsset::from(Route::Sim);
            let mut lock = lock.0.borrow_mut();
            let day = lock.day.as_mut().expect("a day");
            day.kept.lock(&at.key(), DayLock::Manual, true, 0);
            lock.changed = true;
        }),
        ("auto-flatten", |lock| {
            let seat = lock.seat();
            seat.tell_open(Route::Sim, Some(Decimal::from(-1300)));
            lock.check_flatten(Route::Sim).expect("fires");
        }),
    ];
    for (row, act) in locks {
        for (when, before, since) in [("before", act, nothing), ("since", nothing, act)] {
            let rules = loss_on(LossBasis::Net, 1200);
            let hidden = Hidden::new("trading-lock-day-locks", &rules, before);
            let hosted = hidden.open();
            since(&hosted.handle);
            assert!(refused(&hosted.handle), "{row} {when}: it waits");
            // A win since the start buys no lock back.
            (hosted.handle).record_close(Route::Sim, &closed(at(20), 1, 5000));
            hidden.back();
            read_again(&hosted);
            assert!(refused(&hosted.handle), "{row} {when}");
            hosted.save();
            assert!(refused(&hidden.home.open().handle), "{row} {when}: saved");
        }
    }
    let hidden = Hidden::new("trading-lock-day-asset", &profile(), |lock| {
        lock.lock_now(sim).expect("dated");
    });
    let hosted = hidden.open();
    hidden.back();
    read_again(&hosted);
    assert!(matches!(hosted.handle.judge(sim, None), Answer::Refuse(_)));
    assert!(!refused(&hosted.handle), "only the asset he locked");
}

#[test]
fn rules_joined_are_looser_than_neither() {
    let mut paused = only(LockRule::Pause);
    paused.assets.insert("WIN".to_owned(), profile());
    let mut cutoff = only(LockRule::Cutoff);
    cutoff.cutoff.when_day_negative = false;
    cutoff.mode = LockMode::Warn;
    let mut other_cutoff = only(LockRule::Cutoff);
    other_cutoff.cutoff.at = ClockTime::hm(11, 0);
    other_cutoff.cutoff.when_last_trade_lost = false;
    let mut no_flatten = loss_on(LossBasis::Peak, 500);
    no_flatten.auto_flatten.enabled = false;
    let mut off = profile();
    off.enabled = false;
    off.assets
        .insert("WDO".to_owned(), loss_on(LossBasis::Gross, 700));
    let all = [
        LockRules::default(),
        profile(),
        Preset::Strict.rules(LockMode::Warn),
        loss_on(LossBasis::Gross, 2000),
        paused,
        cutoff,
        other_cutoff,
        no_flatten,
        off,
    ];
    for (one, left) in all.iter().enumerate() {
        for (two, right) in all.iter().enumerate() {
            let joined = left.strictest(right);
            assert!(!joined.loosens(left), "{one} with {two}");
            assert!(!joined.loosens(right), "{one} with {two}");
            joined.validate().expect("rules the lock can hold");
        }
    }
}

/// An agent's loosening waits out the day it was asked on; the day that did
/// not read does not let it in, once it reads.
#[test]
fn an_agents_waiting_loosening_waits_again_once_the_day_reads() {
    let hidden = Hidden::new("trading-lock-day-wait", &profile(), |lock| {
        lock.set_rules_by(LockRules::default(), Actor::Agent)
            .expect("waits");
    });
    let hosted = hidden.open();
    hosted.save();
    hidden.back();
    read_again(&hosted);
    let flat = hosted.handle.seat();
    flat.tell_open(Route::Sim, None);
    hosted.handle.tell(at(11), today(), ClockTime::hm(9, 11));
    assert_eq!(hosted.handle.report().rules, profile());
    assert!(hosted.handle.agent_loosening_waits());
}

/// The cutoff passed over the saved losing day before the win that came while
/// it did not read: the win buys it back no more than if it had read.
#[test]
fn a_cutoff_the_saved_day_met_before_a_later_win_stands() {
    let hidden = Hidden::new("trading-lock-day-cutoff", &only(LockRule::Cutoff), |lock| {
        lose(lock, 0, 50)
    });
    let hosted = hidden.home.open();
    hosted.handle.tell(at(200), today(), ClockTime::hm(12, 20));
    (hosted.handle).record_close(Route::Sim, &closed(at(200), 1, 100));
    hosted.handle.tell(at(201), today(), ClockTime::hm(12, 21));
    hidden.back();
    read_again(&hosted);
    assert!(refused(&hosted.handle));
}

/// Asked while the day does not read, the wait is on disk too: the app may
/// close before it ever does.
#[test]
fn a_loosening_an_agent_asks_while_the_day_does_not_read_waits_over_a_restart() {
    let hidden = Hidden::new("trading-lock-day-wait-restart", &profile(), |_| {});
    let hosted = hidden.open();
    (hosted.handle)
        .set_rules_by(LockRules::default(), Actor::Agent)
        .expect("waits");
    hosted.save_at_exit();
    hidden.back();
    let restarted = hidden.open();
    let flat = restarted.handle.seat();
    flat.tell_open(Route::Sim, None);
    (restarted.handle).tell(at(11), today(), ClockTime::hm(9, 11));
    assert_eq!(restarted.handle.report().rules, profile());
    assert!(restarted.handle.agent_loosening_waits());
}

/// Midnight passes while the damaged day cannot be copied: the new day does
/// not go over the only record of the old one either.
#[test]
fn a_new_date_keeps_a_day_that_never_read_aside_before_replacing_it() {
    let home = Home::new("trading-lock-day-roll");
    std::fs::write(&home.day, DAMAGED).expect("damaged");
    let hosted = home.open();
    hosted.handle.tell(at(1), today(), ClockTime::hm(9, 0));
    hosted.handle.tell(at(900), tomorrow(), ClockTime::hm(0, 0));
    let aside = store::beside(&home.day, &format!("unreadable-{}", at(900)));
    let staged = refuse_writes(&aside);
    hosted.save();
    let left = std::fs::read_to_string(&home.day).expect("still there");
    assert_eq!(left, DAMAGED);
    assert!(hosted.handle.report().not_saved.day.is_some(), "said");

    std::fs::remove_dir_all(staged).expect("writes go again");
    hosted.save_at_exit();
    assert_eq!(std::fs::read_to_string(aside).expect("kept"), DAMAGED);
    let saved = store::read_day(&home.day).expect("reads").expect("a day");
    assert_eq!(saved.session_date, tomorrow().iso());
}

#[test]
fn a_day_of_an_earlier_date_adds_nothing_and_a_new_date_ends_the_notice() {
    let lost = |lock: &LockHandle| lose(lock, 0, 1300);
    let hidden = Hidden::new("trading-lock-day-old", &profile(), lost);
    let hosted = hidden.home.open();
    hosted.handle.tell(at(10), tomorrow(), ClockTime::hm(9, 0));
    lose(&hosted.handle, 10, 40);
    hidden.back();
    read_again(&hosted);
    let report = hosted.handle.report();
    assert_eq!(report.routes[0].result_points, "-40");
    assert_eq!(report.day_unread, None);
    hosted.save();
    let restarted = hidden.home.open().handle.report();
    assert_eq!(restarted.routes[0].result_points, "-40", "saved");

    let hidden = Hidden::new("trading-lock-day-next", &profile(), lost);
    let hosted = hidden.open();
    let late = hosted.day_to_read().expect("due");
    hidden.back();
    let late = late.read();
    hosted.handle.tell(at(900), tomorrow(), ClockTime::hm(9, 0));
    assert_eq!(hosted.handle.report().day_unread, None);
    assert!(hosted.day_to_read().is_none(), "yesterday's now");
    hosted.join_day(late);
    assert_eq!(hosted.handle.report().routes[0].result_points, "0");
}

/// The empty day of the first frame used to go over the damaged one.
#[test]
fn a_damaged_day_is_kept_aside_before_today_is_saved_and_still_said() {
    let home = Home::new("trading-lock-day-damaged");
    for damaged in [DAMAGED, "", "version = 99\nday = {}\n"] {
        std::fs::write(&home.day, damaged).expect("damaged");
        let _ = std::fs::remove_file(home.day.with_file_name(store::RECORD_FILE));
        let hosted = home.open();
        hosted.handle.tell(at(1), today(), ClockTime::hm(9, 0));
        hosted.save();
        let left = std::fs::read_to_string(&home.day).expect("still there");
        assert_eq!(left, damaged, "nothing goes over it yet");

        read_again(&hosted);
        lose(&hosted.handle, 1, 40);
        hosted.save();
        let unread = hosted.handle.report().day_unread;
        assert!(unread.expect("said").ends_with("a copy was kept beside it"));
        let kept = std::fs::read_dir(home.day.parent().expect("a home"))
            .expect("the home reads")
            .map(|file| file.expect("an entry").path())
            .filter(|path| path.display().to_string().contains("day.unreadable-"))
            .any(|path| std::fs::read_to_string(path).expect("kept") == damaged);
        assert!(kept, "{damaged:?}");
        let restarted = home.open().handle.report();
        assert_eq!(restarted.routes[0].result_points, "-40", "today is saved");
    }

    std::fs::write(&home.day, DAMAGED).expect("damaged");
    let _ = std::fs::remove_file(home.day.with_file_name(store::RECORD_FILE));
    let hosted = home.open();
    hosted.handle.tell(at(2), today(), ClockTime::hm(9, 0));
    let aside = store::beside(&home.day, &format!("unreadable-{}", at(2)));
    let staged = refuse_writes(&aside);
    read_again(&hosted);
    hosted.save();
    let left = std::fs::read_to_string(&home.day).expect("still there");
    assert_eq!(left, DAMAGED, "not replaced while no copy can be kept");
    std::fs::remove_dir_all(staged).expect("writes go again");
    hosted.save_at_exit();
    assert_eq!(std::fs::read_to_string(aside).expect("kept"), DAMAGED);
    let said = home.open().handle.report().day_unread;
    assert!(said.is_some(), "the day stays one not known");
}

#[test]
fn the_day_is_read_again_every_few_seconds_and_at_exit() {
    let hidden = Hidden::new("trading-lock-day-pace", &profile(), |lock| {
        lose(lock, 0, 1300);
    });
    let hosted = hidden.open();
    let due = |after_ms: i64| {
        let now_ms = at(10) + after_ms;
        hosted.handle.tell(now_ms, today(), ClockTime::hm(9, 10));
        hosted.day_to_read().is_some()
    };
    assert_eq!(
        [due(0), due(1), due(4_999), due(5_000), due(5_001)],
        [true, false, false, true, false]
    );
    lose(&hosted.handle, 11, 40);
    hidden.back();
    hosted.save_at_exit();
    let saved = hidden.home.open().handle.report();
    assert_eq!(saved.routes[0].result_points, "-1340");
    assert!(saved.routes[0].locked);

    let missing = Home::new("trading-lock-day-missing").open();
    assert!(missing.day_to_read().is_none());
    assert_eq!(missing.handle.report().day_unread, None, "no file, no word");
}
