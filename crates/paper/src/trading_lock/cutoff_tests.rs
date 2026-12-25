//! The cutoff: from its time on, no entries while the day is down or its
//! last position lost, by the switched-on conditions; once tripped it
//! stands for the session date, through a later gain and a restart.

use super::*;

const NOON: ClockTime = ClockTime::hm(12, 0);

/// The cutoff on, both conditions as `day` and `last` say.
fn cutoff(day: bool, last: bool) -> LockRules {
    let mut rules = only(LockRule::Cutoff);
    rules.cutoff.when_day_negative = day;
    rules.cutoff.when_last_trade_lost = last;
    rules
}

/// A SIM day under `rules`: each close is `(opened minute, pnl)`, one
/// position per opened minute, then the lock is told `time`.
fn day_at(rules: LockRules, closes: &[(i64, i64)], time: ClockTime) -> TradingLock {
    let mut lock = lock_on(rules);
    for (opened, pnl) in closes {
        lock.tell(at(*opened + 5), today(), ClockTime::hm(9, 0));
        lock.record_close(Route::Sim, &closed(at(*opened), 1, *pnl));
    }
    lock.tell(at(200), today(), time);
    lock
}

/// A row: its name, the rules, the day's closes, the time told and the verdict.
type Case<'a> = (&'a str, LockRules, &'a [(i64, i64)], ClockTime, Seen);

#[test]
fn the_cutoff_stops_entries_from_its_time_by_each_condition() {
    let mut warn = cutoff(true, true);
    warn.mode = LockMode::Warn;
    let mut off = cutoff(true, true);
    off.cutoff.enabled = false;
    let down: &[(i64, i64)] = &[(0, -100)];
    let up_last_lost: &[(i64, i64)] = &[(0, 300), (20, -100)];
    let down_last_won: &[(i64, i64)] = &[(0, -300), (20, 100)];
    // Two partial exits of one position: +200 and -150 sum to a gain.
    let partials: &[(i64, i64)] = &[(0, 200), (0, -150)];
    let cases: [Case<'_>; 12] = [
        (
            "before 12:00, a day down",
            cutoff(true, true),
            down,
            ClockTime::hm(11, 59),
            Pass,
        ),
        (
            "12:00, a day down",
            cutoff(true, true),
            down,
            NOON,
            Refuse(LockRule::Cutoff),
        ),
        (
            "12:00, up but the last position lost",
            cutoff(true, true),
            up_last_lost,
            NOON,
            Refuse(LockRule::Cutoff),
        ),
        (
            "12:00, up and the last position won",
            cutoff(true, true),
            partials,
            NOON,
            Pass,
        ),
        (
            "both conditions off",
            cutoff(false, false),
            down,
            NOON,
            Pass,
        ),
        ("the rule off", off, down, NOON, Pass),
        (
            "day alone, up but the last lost",
            cutoff(true, false),
            up_last_lost,
            NOON,
            Pass,
        ),
        (
            "day alone, down though the last won",
            cutoff(true, false),
            down_last_won,
            NOON,
            Refuse(LockRule::Cutoff),
        ),
        (
            "last alone, down though the last won",
            cutoff(false, true),
            down_last_won,
            NOON,
            Pass,
        ),
        (
            "last alone, up but the last lost",
            cutoff(false, true),
            up_last_lost,
            NOON,
            Refuse(LockRule::Cutoff),
        ),
        ("no close yet", cutoff(true, true), &[], NOON, Pass),
        (
            "warn mode says it",
            warn,
            down,
            NOON,
            Warn(LockRule::Cutoff),
        ),
    ];
    for (name, rules, closes, time, want) in cases {
        let lock = day_at(rules, closes, time);
        assert_eq!(
            seen(&lock.judge(Route::Sim, Some(&flat_entry(1, None)))),
            want,
            "{name}"
        );
        assert_eq!(
            seen(&lock.judge(Route::Demo, None)),
            Pass,
            "{name}: DEMO has no day"
        );
    }
}

#[test]
fn the_sentence_names_the_time_and_each_condition_that_tripped() {
    let lock = day_at(cutoff(true, true), &[(0, 300), (20, -400)], NOON);
    let view = &lock.report().routes[0];
    assert_eq!(view.rule, Some(LockRule::Cutoff));
    assert_eq!(
        view.why.as_deref(),
        Some(
            "from 12:00 the day is at -100 pts and the last position lost 400 pts - \
             no entries until the next session"
        )
    );
    assert_eq!(view.size_allowed_now.as_deref(), Some("0"));
}

#[test]
fn a_tripped_cutoff_stands_through_a_later_gain_and_a_restart() {
    let mut lock = day_at(cutoff(true, true), &[(0, -100)], NOON);
    lock.tell(at(210), today(), ClockTime::hm(12, 10));
    lock.record_close(Route::Sim, &closed(at(100), 1, 500));
    assert_eq!(lock.report().routes[0].result_points, "400");
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Refuse(LockRule::Cutoff)
    );

    let saved = lock.take_changed().expect("the day moved");
    let text = toml::to_string(&saved).expect("day serializes");
    let read: LockDay = toml::from_str(&text).expect("day reads");
    assert_eq!(read, saved);
    let mut restarted = TradingLock::new(cutoff(true, true), Some(read));
    restarted.tell(at(220), today(), ClockTime::hm(12, 20));
    assert_eq!(
        seen(&restarted.judge(Route::Sim, None)),
        Refuse(LockRule::Cutoff)
    );
}

#[test]
fn a_rules_file_without_the_cutoff_reads_with_it_off_and_a_bad_time_is_refused() {
    let dir = ScratchDir::new("trading-lock-cutoff-file");
    let path = dir.path().join(store::RULES_FILE);
    std::fs::write(&path, "mode = \"refuse\"\n[max_size]\nenabled = true\n").expect("written");
    let rules = store::load_rules(&path);
    assert!(rules.max_size.enabled);
    assert_eq!(rules.cutoff, CutoffRule::default());
    assert!(!rules.cutoff.enabled);

    std::fs::write(&path, "[cutoff]\nenabled = true\nat = \"11:30\"\n").expect("written");
    assert_eq!(store::load_rules(&path).cutoff.at, ClockTime::hm(11, 30));
    std::fs::write(&path, "[cutoff]\nenabled = true\nat = \"24:00\"\n").expect("written");
    assert_eq!(store::load_rules(&path), LockRules::default(), "unreadable");

    let field = RULE_FIELDS
        .iter()
        .find(|field| field.key == "cutoff.at")
        .expect("a row");
    let mut typed = LockRules::default();
    field.read(&mut typed, " 13:05 ").expect("a time reads");
    assert_eq!(
        (typed.cutoff.at, field.text(&typed)),
        (ClockTime::hm(13, 5), "13:05".to_owned())
    );
    let refused = field.read(&mut typed, "noon").expect_err("not a time");
    assert!(
        refused
            .to_string()
            .contains("the cutoff time must be a time like 12:00: 'noon'")
    );
}

#[test]
fn a_set_loosens_the_cutoff_when_later_off_or_a_condition_off() {
    type Change = fn(&mut LockRules);
    let cases: [(&str, Change, bool); 6] = [
        (
            "later",
            |rules| rules.cutoff.at = ClockTime::hm(13, 0),
            true,
        ),
        (
            "earlier",
            |rules| rules.cutoff.at = ClockTime::hm(11, 0),
            false,
        ),
        ("off", |rules| rules.cutoff.enabled = false, true),
        (
            "day condition off",
            |rules| rules.cutoff.when_day_negative = false,
            true,
        ),
        (
            "last condition off",
            |rules| rules.cutoff.when_last_trade_lost = false,
            true,
        ),
        ("the same", |_| {}, false),
    ];
    for (name, change, loosens) in cases {
        let mut rules = cutoff(true, true);
        change(&mut rules);
        assert_eq!(rules.loosens(&cutoff(true, true)), loosens, "{name}");
    }
}
