//! A rules file that does not read: every rule off and orders free, as
//! before, but said aloud; a copy of the last rules that read, and putting
//! them back without losing the broken file.

use super::*;

const BROKEN: &str = "[max_size]\nenabled = \"yes\"\n";
/// A day file or a record cut short.
pub(super) const DAMAGED: &str = "version = 1\nday = \"half";

pub(super) struct Home {
    _dir: ScratchDir,
    pub rules: std::path::PathBuf,
    pub day: std::path::PathBuf,
}

impl Home {
    pub fn new(name: &str) -> Self {
        let dir = ScratchDir::new(name);
        let rules = dir.path().join(store::RULES_FILE);
        let day = dir.path().join(store::DAY_FILE);
        Self {
            _dir: dir,
            rules,
            day,
        }
    }

    pub fn open(&self) -> store::HostedLock {
        store::HostedLock::open(self.rules.clone(), self.day.clone())
    }

    fn last_good(&self) -> std::path::PathBuf {
        self.rules.with_file_name(store::LAST_GOOD_FILE)
    }

    /// The files set aside beside the rules, by name.
    fn set_aside(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.rules.parent().expect("a home"))
            .expect("the home reads")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .into_string()
                    .expect("a name")
            })
            .filter(|name| name.starts_with("trading-lock.unreadable-"))
            .collect();
        names.sort();
        names
    }
}

pub(super) fn write_rules(path: &std::path::Path, rules: &LockRules) {
    std::fs::write(path, toml::to_string(rules).expect("rules serialize")).expect("written");
}

/// Refuse every durable write of `path`: a folder holds the name it stages
/// its temporary file under. Answers the folder; removing it lifts this.
fn refuse_writes(path: &std::path::Path) -> std::path::PathBuf {
    let mut staged = path.to_owned().into_os_string();
    staged.push(".tmp");
    let staged = std::path::PathBuf::from(staged);
    std::fs::create_dir(&staged).expect("a folder where the write stages");
    std::fs::write(staged.join("inside"), "x").expect("not empty");
    staged
}

#[test]
fn an_unreadable_rules_file_leaves_every_rule_off_and_says_so() {
    let home = Home::new("trading-lock-unreadable-state");
    std::fs::write(&home.rules, BROKEN).expect("written");

    let hosted = home.open();
    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    let report = hosted.handle.report();

    assert_eq!(report.rules, LockRules::default(), "every rule off");
    let LockRulesState::Unreadable {
        path,
        reason,
        last_good,
    } = &report.rules_file
    else {
        panic!(
            "the read says the file is unreadable: {:?}",
            report.rules_file
        );
    };
    assert_eq!(path, &home.rules.display().to_string());
    assert!(
        reason.contains("line 2"),
        "the reason names where: {reason}"
    );
    assert!(!reason.contains('\n'), "the reason is one line: {reason}");
    assert!(!last_good, "no copy was ever kept");
    assert_eq!(
        hosted.handle.judge(Route::Sim, Some(&flat_entry(9, None))),
        Verdict::Pass,
        "orders are not blocked"
    );
    hosted.save();
    assert_eq!(
        std::fs::read_to_string(&home.rules).expect("still there"),
        BROKEN,
        "opening never touches the broken file"
    );
    assert!(home.set_aside().is_empty(), "nothing set aside yet");
}

/// A stored limit the day cannot be computed with, in the rules, an asset's
/// section, the copy kept to restore or the saved day: the shipped number
/// stands in for it and every other rule stays as written.
#[test]
fn a_stored_limit_too_large_to_compute_reads_as_the_shipped_one() {
    let limited = |limit: Decimal, wins: Decimal| {
        let mut rules = profile();
        rules.max_size.contracts = Decimal::from(3);
        let mut win = rules.clone();
        rules.daily_loss.limit_points = limit;
        win.daily_loss.limit_points = wins;
        rules.assets.insert("WIN".to_owned(), win);
        rules
    };
    let stored = limited(Decimal::MAX, Decimal::MIN);
    let read = limited(Decimal::from(1000), Decimal::from(1000));
    let home = Home::new("trading-lock-huge-limit");
    write_rules(&home.rules, &stored);
    let day = LockDay {
        session_date: today().iso(),
        rules: stored.clone(),
        routes: BTreeMap::new(),
        killed: false,
    };
    store::save_day(&home.day, &day).expect("saved");

    let hosted = home.open();
    let saved = hosted.handle.report();
    assert_eq!(saved.rules, read, "the saved day");
    assert_eq!(saved.next_rules, None, "the rules wanted");
    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    let win = RouteAsset {
        route: Route::Sim,
        asset: "WIN",
    };
    hosted.handle.record_close(win, &closed(at(1), 1, -1000));
    assert!(
        matches!(hosted.handle.judge(win, None), Verdict::Refuse(_)),
        "a day at the shipped limit is locked"
    );

    std::fs::write(&home.rules, BROKEN).expect("written");
    write_rules(&home.last_good(), &stored);
    assert_eq!(home.open().handle.restorable(), Some(read), "the copy");
}

#[test]
fn a_missing_rules_file_reads_as_no_rules_and_no_warning() {
    let home = Home::new("trading-lock-missing-state");
    let hosted = home.open();
    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    let report = hosted.handle.report();
    assert_eq!(report.rules, LockRules::default());
    assert_eq!(report.rules_file, LockRulesState::Read, "no banner");
    hosted.save();
    assert!(!home.last_good().exists(), "nothing read, nothing copied");
}

#[test]
fn a_good_load_and_every_save_keep_a_last_good_copy() {
    let home = Home::new("trading-lock-last-good");
    write_rules(&home.rules, &profile());

    let hosted = home.open();
    assert_eq!(hosted.handle.report().rules_file, LockRulesState::Read);
    assert_eq!(store::load_rules(&home.last_good()), profile(), "the load");

    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    let edited = loss_on(LossBasis::Gross, 900);
    hosted
        .handle
        .set_rules(edited.clone())
        .expect("valid rules");
    hosted.save();
    assert_eq!(store::load_rules(&home.rules), edited);
    assert_eq!(store::load_rules(&home.last_good()), edited, "the save");
}

#[test]
fn restore_brings_back_the_last_rules_and_keeps_the_broken_file_aside() {
    let home = Home::new("trading-lock-restore");
    write_rules(&home.rules, &profile());
    drop(home.open());
    std::fs::write(&home.rules, BROKEN).expect("broken by hand");

    let hosted = home.open();
    hosted.handle.tell(at(1), today(), ClockTime::hm(9, 0));
    assert!(matches!(
        hosted.handle.report().rules_file,
        LockRulesState::Unreadable {
            last_good: true,
            ..
        }
    ));

    hosted
        .handle
        .restore_last_good(Actor::Agent)
        .expect("an agent may put the trader's own rules back");
    let report = hosted.handle.report();
    assert_eq!(report.rules, profile(), "today's rules are back");
    assert_eq!(report.next_rules, None);
    assert_eq!(report.rules_file, LockRulesState::Read, "the banner goes");
    hosted.save();

    assert_eq!(store::load_rules(&home.rules), profile(), "written back");
    let aside = home.set_aside();
    assert_eq!(aside, [format!("trading-lock.unreadable-{}.toml", at(1))]);
    let kept = home.rules.with_file_name(&aside[0]);
    assert_eq!(std::fs::read_to_string(kept).expect("kept"), BROKEN);

    assert_eq!(
        hosted.handle.restore_last_good(Actor::Trader),
        Err(PaperError::refused(
            "the rules file reads - there is nothing to restore"
        )),
    );
}

#[test]
fn restore_on_a_day_with_activity_still_puts_the_rules_back_today() {
    let home = Home::new("trading-lock-restore-active");
    write_rules(&home.rules, &loss_on(LossBasis::Net, 1200));
    drop(home.open());
    std::fs::write(&home.rules, BROKEN).expect("broken by hand");

    let hosted = home.open();
    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    hosted
        .handle
        .record_close(Route::Sim, &closed(OPEN_MS, 3, -1300));
    assert_eq!(
        hosted.handle.judge(Route::Sim, Some(&flat_entry(1, None))),
        Verdict::Pass,
        "off while unreadable"
    );
    hosted
        .handle
        .restore_last_good(Actor::Trader)
        .expect("restored");
    assert_eq!(hosted.handle.report().next_rules, None, "not deferred");
    assert!(matches!(
        hosted.handle.judge(Route::Sim, Some(&flat_entry(1, None))),
        Verdict::Refuse(_)
    ));
}

#[test]
fn without_a_copy_restore_is_refused_and_a_save_still_keeps_the_broken_file() {
    let home = Home::new("trading-lock-no-copy");
    std::fs::write(&home.rules, BROKEN).expect("written");

    let hosted = home.open();
    hosted.handle.tell(at(2), today(), ClockTime::hm(9, 0));
    assert_eq!(
        hosted.handle.restore_last_good(Actor::Trader),
        Err(PaperError::refused(
            "no copy of the last rules that read is kept"
        )),
    );
    // Saving the very rules it fell back to still replaces the file.
    hosted
        .handle
        .set_rules(LockRules::default())
        .expect("valid rules");
    assert_eq!(hosted.handle.report().rules_file, LockRulesState::Read);
    hosted.save();

    assert_eq!(store::load_rules(&home.rules), LockRules::default());
    assert_eq!(
        home.set_aside(),
        [format!("trading-lock.unreadable-{}.toml", at(2))]
    );
    assert_eq!(store::load_rules(&home.last_good()), LockRules::default());
}

/// A day saved under 500 points before the file broke, and a copy of the
/// looser 1,200 kept after it: the lock reopened on the broken file.
fn a_stricter_saved_day(name: &str) -> (Home, store::HostedLock) {
    let home = Home::new(name);
    write_rules(&home.rules, &loss_on(LossBasis::Net, 500));
    let first = home.open();
    first.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    first
        .handle
        .record_close(Route::Sim, &closed(OPEN_MS, 1, -100));
    first.save();
    drop(first);
    write_rules(&home.rules, &loss_on(LossBasis::Net, 1200));
    drop(home.open());
    std::fs::write(&home.rules, BROKEN).expect("broken by hand");

    let hosted = home.open();
    hosted.handle.tell(at(1), today(), ClockTime::hm(9, 0));
    let report = hosted.handle.report();
    assert_eq!(report.rules, loss_on(LossBasis::Net, 500), "the day stands");
    assert!(matches!(
        report.rules_file,
        LockRulesState::Unreadable {
            last_good: true,
            ..
        }
    ));
    (home, hosted)
}

#[test]
fn the_traders_restore_never_loosens_a_saved_day() {
    let (_home, hosted) = a_stricter_saved_day("trading-lock-restore-stricter-trader");
    hosted
        .handle
        .restore_last_good(Actor::Trader)
        .expect("restored");
    let report = hosted.handle.report();
    assert_eq!(
        report.rules,
        loss_on(LossBasis::Net, 500),
        "today unchanged"
    );
    assert_eq!(report.next_rules, Some(loss_on(LossBasis::Net, 1200)));
    assert!(!hosted.handle.agent_loosening_waits());
}

#[test]
fn an_agents_restore_never_loosens_a_saved_day_and_waits() {
    let (home, hosted) = a_stricter_saved_day("trading-lock-restore-stricter-agent");
    hosted
        .handle
        .restore_last_good(Actor::Agent)
        .expect("restored");
    let report = hosted.handle.report();
    assert_eq!(
        report.rules,
        loss_on(LossBasis::Net, 500),
        "today unchanged"
    );
    assert_eq!(report.next_rules, Some(loss_on(LossBasis::Net, 1200)));
    assert!(hosted.handle.agent_loosening_waits(), "the loosening waits");
    hosted.save();
    assert!(home.rules.with_file_name(store::WAIT_FILE).exists());
    assert_eq!(home.set_aside().len(), 1, "the broken file is kept");
}

#[test]
fn a_broken_file_that_cannot_be_kept_aside_is_not_replaced_and_still_said() {
    let home = Home::new("trading-lock-not-kept");
    std::fs::create_dir(&home.rules).expect("a folder where the rules go");
    let hosted = home.open();
    hosted.handle.tell(at(3), today(), ClockTime::hm(9, 0));
    assert!(matches!(
        hosted.handle.rules_file(),
        LockRulesState::Unreadable { .. }
    ));

    hosted.handle.set_rules(profile()).expect("valid rules");
    hosted.save();
    let reason = hosted.handle.report().not_saved.rules.expect("said");
    assert!(
        reason.contains(": it could not be kept aside to be replaced: "),
        "{reason}"
    );
    assert_eq!(hosted.handle.report().rules, profile(), "in use");
    assert!(home.rules.is_dir(), "nothing replaced it");
    assert!(home.set_aside().is_empty());
}

#[test]
fn a_second_broken_file_at_the_same_time_never_overwrites_the_first() {
    let home = Home::new("trading-lock-aside-twice");
    for broken in [BROKEN, "[stop]\nenabled = 1\n"] {
        std::fs::write(&home.rules, broken).expect("broken by hand");
        let hosted = home.open();
        hosted.handle.tell(at(4), today(), ClockTime::hm(9, 0));
        hosted
            .handle
            .set_rules(LockRules::default())
            .expect("valid rules");
        hosted.save();
    }
    let first = format!("trading-lock.unreadable-{}.toml", at(4));
    let second = format!("trading-lock.unreadable-{}-1.toml", at(4));
    assert_eq!(home.set_aside(), [second.clone(), first.clone()], "by name");
    let read = |name: &str| std::fs::read_to_string(home.rules.with_file_name(name));
    assert_eq!(read(&first).expect("kept"), BROKEN);
    assert_eq!(read(&second).expect("kept"), "[stop]\nenabled = 1\n");
}

/// The file can be kept aside, but the write over it is refused: the rules
/// are in use, said, tried again, and the broken file is copied once.
#[test]
fn rules_refused_over_a_broken_file_are_said_until_a_later_write_lands() {
    for again in [Again::DayChange, Again::SameRules, Again::Exit] {
        let home = Home::new("trading-lock-not-written");
        std::fs::write(&home.rules, BROKEN).expect("broken by hand");
        let hosted = home.open();
        hosted.handle.tell(at(5), today(), ClockTime::hm(9, 0));
        let staged = refuse_writes(&home.rules);
        hosted.handle.set_rules(profile()).expect("valid rules");
        hosted.save();
        try_again(&hosted, again);

        let report = hosted.handle.report();
        assert_eq!(report.rules, profile(), "{again:?}: in use");
        assert_eq!(report.rules_file, LockRulesState::Read);
        let why = report.not_saved.rules.expect("said");
        assert!(
            why.starts_with(&home.rules.display().to_string())
                && why.contains("; the file there does not read: ")
                && why.contains("line 2"),
            "{again:?}: {why}"
        );
        let left = std::fs::read_to_string(&home.rules).expect("still there");
        assert_eq!(left, BROKEN, "nothing replaced it");
        assert_eq!(home.set_aside().len(), 1, "{again:?}: kept aside once");

        std::fs::remove_dir_all(&staged).expect("writes go again");
        try_again(&hosted, again);
        assert!(!hosted.handle.files_fault(), "{again:?}: the notice goes");
        assert_eq!(store::load_rules(&home.rules), profile(), "{again:?}");
        assert_eq!(home.set_aside().len(), 1, "{again:?}: kept aside once");
    }
}

#[test]
fn restore_waits_for_tomorrow_while_a_position_is_open() {
    let home = Home::new("trading-lock-restore-open");
    write_rules(&home.rules, &loss_on(LossBasis::Net, 1200));
    drop(home.open());
    std::fs::write(&home.rules, BROKEN).expect("broken by hand");

    let hosted = home.open();
    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    hosted
        .handle
        .record_close(Route::Sim, &closed(OPEN_MS, 1, -100));
    let seat = hosted.handle.seat();
    seat.tell_open(Route::Sim, Some(Decimal::from(-10)));
    hosted
        .handle
        .restore_last_good(Actor::Trader)
        .expect("restored");
    let report = hosted.handle.report();
    assert_eq!(report.rules, LockRules::default(), "today unchanged");
    assert_eq!(report.next_rules, Some(loss_on(LossBasis::Net, 1200)));
}

/// A sidecar's retired risk-per-trade switch is read into the mode once,
/// only while no rules file exists; a rules file wins whatever it says.
#[test]
fn the_retired_risk_lock_becomes_the_mode_once_and_a_rules_file_wins() {
    use LockMode::{Refuse, Warn};
    let rows: [(&str, Option<LockMode>, Option<bool>, LockMode); 5] = [
        ("no file, the old switch down", None, Some(false), Warn),
        ("no file, the old switch up", None, Some(true), Refuse),
        ("no file, never touched", None, None, Refuse),
        ("a file in refuse wins", Some(Refuse), Some(false), Refuse),
        ("a file in warn wins", Some(Warn), Some(true), Warn),
    ];
    for (row, file, old, wanted) in rows {
        let home = Home::new("trading-lock-retired-risk-lock");
        if let Some(mode) = file {
            write_rules(&home.rules, &Preset::Off.rules(mode));
        }
        home.open().adopt_retired_risk_lock(old);
        let reopened = home.open();
        assert_eq!(reopened.handle.mode(""), wanted, "{row}: saved");
        assert_eq!(
            home.rules.exists(),
            file.is_some() || old == Some(false),
            "{row}"
        );
        // The trader's later choice stands over the old switch.
        let other = if wanted == Warn { Refuse } else { Warn };
        reopened
            .handle
            .set_rules(Preset::Off.rules(other))
            .expect("an edit");
        reopened.save();
        reopened.adopt_retired_risk_lock(old);
        assert_eq!(home.open().handle.mode(""), other, "{row}: read only once");
    }
}

/// How a write the disk refused is tried again once it can land.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Again {
    /// The day changes: a close is counted.
    DayChange,
    /// The trader saves the same rules again.
    SameRules,
    Exit,
}

/// The lock on today under Standard, its rules saved, then `path` refusing
/// writes.
fn refused(home: &Home, path: &std::path::Path) -> (store::HostedLock, std::path::PathBuf) {
    write_rules(&home.rules, &profile());
    let hosted = home.open();
    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    hosted.save();
    assert_eq!(hosted.handle.report().not_saved, NotSaved::default());
    (hosted, refuse_writes(path))
}

fn try_again(hosted: &store::HostedLock, again: Again) {
    let wanted = hosted.handle.report().wanted().clone();
    match again {
        Again::DayChange => {
            (hosted.handle).record_close(Route::Sim, &closed(OPEN_MS, 1, -1));
            hosted.save();
        }
        Again::SameRules => {
            hosted.handle.set_rules(wanted).expect("valid rules");
            hosted.save();
        }
        Again::Exit => hosted.save_at_exit(),
    }
}

#[test]
fn rules_the_disk_refuses_stay_in_force_and_said_until_a_later_write_lands() {
    let edited = loss_on(LossBasis::Net, 700);
    for again in [Again::DayChange, Again::SameRules, Again::Exit] {
        let home = Home::new("trading-lock-rules-refused");
        let (hosted, staged) = refused(&home, &home.rules);
        hosted.handle.set_rules(edited.clone()).expect("valid");
        hosted.save();

        let report = hosted.handle.report();
        assert_eq!(report.rules, edited, "{again:?}: in force");
        let why = report.not_saved.rules.expect("said");
        let file = format!("{}: ", home.rules.display());
        assert!(why.starts_with(&file) && why.len() > file.len(), "{why}");
        assert_eq!(report.not_saved.day, None, "the day is on disk");
        assert!(hosted.handle.files_fault());
        let restarted = home.open().handle.report();
        assert_eq!(*restarted.wanted(), profile(), "a restart: the old rules");

        try_again(&hosted, again);
        assert!(hosted.handle.report().not_saved.rules.is_some(), "still");
        std::fs::remove_dir_all(&staged).expect("writes go again");
        hosted.save();
        assert_eq!(
            store::load_rules(&home.rules),
            profile(),
            "{again:?}: a save with nothing changed writes nothing"
        );
        try_again(&hosted, again);
        assert_eq!(hosted.handle.report().not_saved, NotSaved::default());
        assert!(!hosted.handle.files_fault(), "{again:?}: the notice goes");
        assert_eq!(*home.open().handle.report().wanted(), edited, "{again:?}");
        assert_eq!(store::load_rules(&home.last_good()), edited, "the copy too");
    }
}

/// A tripped lock takes no more entries, so nothing may change the day
/// again: the refused write itself must be kept and tried again.
#[test]
fn a_tripped_day_the_disk_refuses_is_said_and_a_later_write_keeps_the_lock() {
    for again in [Again::SameRules, Again::Exit] {
        let home = Home::new("trading-lock-day-refused");
        let (hosted, staged) = refused(&home, &home.day);
        (hosted.handle).record_close(Route::Sim, &closed(OPEN_MS, 3, -1300));
        hosted.save();

        let locked = |hosted: &store::HostedLock| {
            hosted.handle.tell(at(9), today(), ClockTime::hm(9, 30));
            let entry = flat_entry(1, None);
            matches!(
                hosted.handle.judge(Route::Sim, Some(&entry)),
                Verdict::Refuse(LockRefusal {
                    rule: LockRule::DailyLoss | LockRule::AutoFlatten,
                    ..
                })
            )
        };
        assert!(locked(&hosted), "{again:?}: tripped");
        let not_saved = hosted.handle.report().not_saved;
        assert!(not_saved.day.is_some(), "{again:?}: said");
        assert_eq!(not_saved.rules, None, "the rules are on disk");
        assert!(locked(&home.open()), "its record still holds the lock");

        std::fs::remove_dir_all(&staged).expect("writes go again");
        try_again(&hosted, again);
        assert_eq!(hosted.handle.report().not_saved, NotSaved::default());
        assert!(locked(&home.open()), "{again:?}: a restart keeps the lock");
    }
}

#[path = "unread_day_tests.rs"]
mod unread_day_tests;
