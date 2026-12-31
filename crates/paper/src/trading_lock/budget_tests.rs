//! What is left of the day's limit, on the trader's 1000 / 250 / 100
//! numbers (the Standard preset): the size it allows each entry, the stop it
//! bounds, and the auto-flatten 100 past it, fired once and kept over a
//! restart.

use super::*;

/// The Standard preset in `mode`, judged through a handle so a seat can
/// tell the open result.
fn standard(mode: LockMode) -> (LockHandle, LockSeat) {
    let handle = LockHandle::new(lock_on(Preset::Standard.rules(mode)));
    let seat = handle.seat();
    (handle, seat)
}

/// The day at `realized` on SIM, with `open` points still open there.
fn day_at(mode: LockMode, realized: i64, open: i64) -> (LockHandle, LockSeat) {
    let (handle, seat) = standard(mode);
    if realized != 0 {
        handle.record_close(Route::Sim, &closed(at(0), 1, realized));
    }
    seat.tell_open(Route::Sim, Some(Decimal::from(open)));
    (handle, seat)
}

/// A row, the day realized and open, the contracts asked, the verdict, the
/// size trimmed to and the size the read allows.
type SizeCase = (&'static str, i64, i64, i64, Seen, Option<i64>, &'static str);

#[test]
fn what_the_day_has_left_sizes_each_entry_and_keeps_a_last_contract() {
    let cases: [SizeCase; 13] = [
        ("day -150", -150, 0, 2, Pass, None, "2"),
        ("day -150, 3 asked", -150, 0, 3, Trim(MaxSize), Some(2), "2"),
        ("day -500: exactly 500 left", -500, 0, 2, Pass, None, "2"),
        ("day -600", -600, 0, 2, Trim(DailyLoss), Some(1), "1"),
        (
            "day -750: 250 left",
            -750,
            0,
            2,
            Trim(DailyLoss),
            Some(1),
            "1",
        ),
        (
            "day -880: the last contract",
            -880,
            0,
            2,
            Trim(DailyLoss),
            Some(1),
            "1",
        ),
        ("day -880, 1 asked", -880, 0, 1, Pass, None, "1"),
        ("day -900: exactly 100 left", -900, 0, 1, Pass, None, "1"),
        ("day -920", -920, 0, 1, Refuse(DailyLoss), None, "0"),
        (
            "realized -400, open -200",
            -400,
            -200,
            2,
            Trim(DailyLoss),
            Some(1),
            "1",
        ),
        ("realized -700, open +200", -700, 200, 2, Pass, None, "2"),
        (
            "open -1050 alone",
            0,
            -1050,
            1,
            Refuse(DailyLoss),
            None,
            "0",
        ),
        (
            "warn mode, day -600",
            -600,
            0,
            2,
            Warn(DailyLoss),
            None,
            "1",
        ),
    ];
    for (name, realized, open, asked, verdict, to, allowed) in cases {
        let mode = if name.starts_with("warn") {
            LockMode::Warn
        } else {
            LockMode::Refuse
        };
        let (handle, _seat) = day_at(mode, realized, open);
        let got = handle.judge(Route::Sim, Some(&flat_entry(asked, Some(100))));
        assert_eq!(seen(&got), verdict, "{name}");
        let trimmed = match &got {
            Answer::Trim { to, .. } => Some(*to),
            _ => None,
        };
        assert_eq!(trimmed, to.map(Decimal::from), "{name}: trimmed to");
        let report = handle.report();
        let sim = &report.routes[0];
        assert_eq!(
            sim.size_allowed_now.as_deref(),
            Some(allowed),
            "{name}: the read"
        );
        assert_eq!(sim.open_points, fmt(Decimal::from(open)), "{name}: open");
    }
}

#[test]
fn a_trim_and_a_warning_say_the_size_in_the_traders_words() {
    let entry = flat_entry(2, Some(100));
    let (refuse, _seat) = day_at(LockMode::Refuse, -600, 0);
    let (warn, _warn_seat) = day_at(LockMode::Warn, -600, 0);
    let sentence = |verdict: Answer| match verdict {
        Answer::Trim { note, .. } | Answer::Warn(note) => note.sentence,
        other => panic!("not a trim: {other:?}"),
    };
    assert_eq!(
        sentence(refuse.judge(Route::Sim, Some(&entry))),
        "trimmed to 1 by the lock - 400 pts left of your 1000 pts day limit allows 1"
    );
    assert_eq!(
        sentence(warn.judge(Route::Sim, Some(&entry))),
        "would be trimmed to 1 by the lock - 400 pts left of your 1000 pts day limit allows 1"
    );
}

#[test]
fn a_reversal_keeps_its_closing_part_whole_and_trims_the_new_side() {
    // Long 2 reversed with one order of 4 at day -600: the 2 that close are
    // never cut, the new side gets the 1 contract the day allows.
    let reversal = Entry {
        quantity: Decimal::from(4),
        reducing: Decimal::TWO,
        held: Decimal::ZERO,
        exposure: Decimal::TWO,
        stop_points: Some(Decimal::from(100)),
    };
    let (handle, _seat) = day_at(LockMode::Refuse, -600, 0);
    let Answer::Trim { to, note } = handle.judge(Route::Sim, Some(&reversal)) else {
        panic!("a reversal over the size is trimmed");
    };
    assert_eq!(to, Decimal::from(3), "close 2, open 1");
    assert!(
        note.sentence.starts_with("trimmed to 1 by the lock"),
        "{}",
        note.sentence
    );
    // Every contract it could open already working on that side: only the
    // close is left, and a close is never judged by its stop.
    let crowded = Entry {
        exposure: Decimal::from(3),
        stop_points: Some(Decimal::from(5000)),
        ..reversal
    };
    assert!(matches!(
        handle.judge(Route::Sim, Some(&crowded)),
        Answer::Trim { to, .. } if to == Decimal::TWO
    ));
}

#[test]
fn a_stop_past_what_the_day_has_left_is_refused() {
    let add = |held: i64, stop: i64| Entry {
        held: Decimal::from(held),
        exposure: Decimal::from(held + 1),
        ..flat_entry(1, Some(stop))
    };
    // (row, realized, entry, verdict): the cap is what is left plus the
    // 100 pts overshoot.
    let cases: [(&str, i64, Entry, Seen); 6] = [
        ("day -880, a 220 stop: 120 + 100", -880, add(0, 220), Pass),
        (
            "day -880, a 221 stop",
            -880,
            add(0, 221),
            Refuse(StopBudget),
        ),
        ("day 0, 2 at a 500 stop", 0, flat_entry(2, Some(500)), Pass),
        (
            "an add stops the whole position: 2 x 500 at day -100",
            -100,
            add(1, 500),
            Pass,
        ),
        (
            "the same add at day -150",
            -150,
            add(1, 500),
            Refuse(StopBudget),
        ),
        (
            "warn mode, day -880, a 221 stop",
            -880,
            add(0, 221),
            Warn(StopBudget),
        ),
    ];
    for (name, realized, entry, verdict) in cases {
        let mode = if name.starts_with("warn") {
            LockMode::Warn
        } else {
            LockMode::Refuse
        };
        let (handle, _seat) = day_at(mode, realized, 0);
        assert_eq!(
            seen(&handle.judge(Route::Sim, Some(&entry))),
            verdict,
            "{name}"
        );
    }
    let (handle, _seat) = day_at(LockMode::Refuse, -880, 0);
    let Answer::Refuse(refusal) = handle.judge(Route::Sim, Some(&add(0, 221))) else {
        panic!("refused");
    };
    assert_eq!(
        refusal.sentence,
        "this entry's stop risks 221 pts (1 x 221 pts) - over the 220 pts left of your day \
         limit with its 100 pts overshoot"
    );
}

#[test]
fn the_day_flattens_once_past_the_limit_and_a_restart_keeps_it() {
    let dir = ScratchDir::new("trading-lock-auto-flatten");
    let day_path = dir.path().join(store::DAY_FILE);
    let (handle, seat) = day_at(LockMode::Refuse, -400, -699);
    assert_eq!(
        handle.check_flatten(Route::Sim),
        None,
        "-1099 is short of -1100"
    );
    seat.tell_open(Route::Sim, Some(Decimal::from(-700)));
    let fired = handle.check_flatten(Route::Sim).expect("-1100 fires");
    assert!(
        fired.ends_with("the lock is closing the position; no entries until tomorrow"),
        "{fired}"
    );
    let Answer::Refuse(standing) = handle.judge(Route::Sim, None) else {
        panic!("the day is locked");
    };
    assert!(
        standing
            .sentence
            .ends_with("or more - no entries until tomorrow"),
        "how the close went is not claimed: {}",
        standing.sentence
    );
    let due = handle
        .flatten_due(Route::Sim)
        .expect("SIM is due to flatten");
    seat.tell_open(Route::Sim, Some(Decimal::from(-900)));
    assert_eq!(handle.check_flatten(Route::Sim), None, "it fires once");
    assert_eq!(handle.flatten_due(Route::Sim), Some(due), "the same firing");
    assert_eq!(
        seen(&handle.judge(Route::Sim, None)),
        Refuse(LockRule::AutoFlatten)
    );
    seat.tell_open(Route::Sim, Some(Decimal::ZERO));
    assert_eq!(
        seen(&handle.judge(Route::Sim, None)),
        Refuse(LockRule::AutoFlatten),
        "a price that comes back does not reopen the day"
    );
    assert_eq!(handle.check_flatten(Route::Demo), None, "DEMO lost nothing");
    assert_eq!(handle.flatten_due(Route::Demo), None);
    let saved = handle.take_changed().expect("the fired state is saved");
    store::save_day(&day_path, &saved).expect("saved");
    drop(seat);
    assert_eq!(
        handle.report().routes[0].open_points,
        "0",
        "a seat leaves with its account"
    );

    let restarted = LockHandle::new(TradingLock::new(
        Preset::Standard.rules(LockMode::Refuse),
        store::read_day(&day_path).expect("reads"),
    ));
    restarted.tell(at(30), today(), ClockTime::hm(9, 0));
    let seat = restarted.seat();
    seat.tell_open(Route::Sim, Some(Decimal::from(-1300)));
    assert_eq!(
        restarted.check_flatten(Route::Sim),
        None,
        "never again this date"
    );
    assert_eq!(
        restarted.flatten_due(Route::Sim),
        None,
        "nothing is sent again"
    );
    assert_eq!(
        seen(&restarted.judge(Route::Sim, None)),
        Refuse(LockRule::AutoFlatten)
    );
    let sim = &restarted.report().routes[0];
    assert_eq!(
        sim.auto_flattened
            .as_ref()
            .map(|fired| fmt(fired.loss_points)),
        Some("1100".to_owned())
    );
    assert_eq!(sim.auto_flatten_at_points, None, "it cannot fire again");
}

#[test]
fn the_auto_flatten_only_speaks_in_warn_mode_and_never_fires_switched_off() {
    let (warn, warn_seat) = day_at(LockMode::Warn, -400, -800);
    let fired = warn.check_flatten(Route::Sim).expect("it says so once");
    assert!(
        fired.ends_with("warn mode: nothing was flattened"),
        "{fired}"
    );
    assert_eq!(warn.flatten_due(Route::Sim), None, "nothing to flatten");
    assert_eq!(
        seen(&warn.judge(Route::Sim, None)),
        Warn(LockRule::AutoFlatten)
    );
    drop(warn_seat);

    let mut rules = Preset::Standard.rules(LockMode::Refuse);
    rules.auto_flatten.enabled = false;
    let handle = LockHandle::new(lock_on(rules));
    let seat = handle.seat();
    seat.tell_open(Route::Sim, Some(Decimal::from(-5000)));
    assert_eq!(handle.check_flatten(Route::Sim), None, "switched off");
    assert_eq!(handle.report().routes[0].auto_flatten_at_points, None);
}
