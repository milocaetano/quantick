//! The trader's edit, on the 2026-12-03 fixture: presets hold the approved
//! numbers, an edit waits for the next session date whichever way it goes,
//! a number the rules cannot hold is refused and changes nothing, and the
//! host saves the edited rules once.

use super::*;

#[test]
fn each_preset_holds_its_numbers_and_keeps_the_mode() {
    let standard = Preset::Standard.rules(LockMode::Refuse);
    assert_eq!(standard, profile(), "Standard is the approved profile");
    assert_eq!(
        (
            standard.max_size.contracts,
            standard.daily_loss.limit_points,
            standard.daily_loss.basis,
            standard.pause.after_losses,
            standard.pause.minutes,
            standard.stop.max_points_per_contract,
        ),
        (
            Decimal::TWO,
            Decimal::from(1000),
            LossBasis::Net,
            2,
            10,
            Decimal::from(500)
        ),
    );
    let cases: [(Preset, [bool; 4], i64, u32); 4] = [
        (Preset::Off, [false; 4], 1000, 10),
        (Preset::Light, [false, true, false, false], 1000, 10),
        (Preset::Standard, [true; 4], 1000, 10),
        (Preset::Strict, [true; 4], 600, 30),
    ];
    for (preset, on, limit, minutes) in cases {
        for mode in [LockMode::Refuse, LockMode::Warn] {
            let rules = preset.rules(mode);
            let switches = [
                rules.max_size.enabled,
                rules.daily_loss.enabled,
                rules.pause.enabled,
                rules.stop.enabled,
            ];
            assert_eq!(switches, on, "{preset:?} switches");
            assert_eq!(
                rules.daily_loss.limit_points,
                Decimal::from(limit),
                "{preset:?}"
            );
            assert_eq!(rules.pause.minutes, minutes, "{preset:?} pause");
            assert_eq!(rules.mode, mode, "{preset:?} keeps the mode");
            assert_eq!(Preset::of(&rules), Some(preset), "{preset:?} reads back");
            assert_eq!(rules.validate(), Ok(()), "{preset:?} is valid");
        }
    }
    assert_eq!(Preset::Off.rules(LockMode::Refuse), LockRules::default());
    let mut custom = profile();
    custom.max_size.contracts = Decimal::from(3);
    assert_eq!(Preset::of(&custom), None, "an edited number is custom");
}

#[test]
fn a_tightening_edit_waits_for_the_next_session_date() {
    let mut lock = lock_on(LockRules::default());
    let _ = lock.take_changed();
    lock.set_rules(profile()).expect("valid rules");
    let three = flat_entry(3, Some(100));
    assert_eq!(seen(&lock.judge(Route::Sim, Some(&three))), Pass, "today");
    let report = lock.report();
    assert_eq!(report.rules, LockRules::default(), "today's rules stand");
    assert_eq!(report.next_rules, Some(profile()));
    assert_eq!(lock.take_changed(), None, "the day itself did not move");

    lock.tell(at(30), tomorrow());
    assert_eq!(
        seen(&lock.judge(Route::Sim, Some(&three))),
        Trim(MaxSize),
        "the next session"
    );
}

#[test]
fn a_loosening_edit_never_unlocks_today() {
    let mut lock = lock_on(loss_on(LossBasis::Net, 1200));
    lose_the_day(&mut lock);
    assert_eq!(seen(&lock.judge(Route::Sim, None)), Refuse(DailyLoss));

    lock.set_rules(Preset::Off.rules(LockMode::Refuse))
        .expect("valid rules");
    lock.tell(at(50), today());
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Refuse(DailyLoss),
        "still locked today"
    );
    assert!(lock.report().routes[0].locked);

    lock.tell(at(50), tomorrow());
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Pass,
        "the next session"
    );
}

/// Puts one number out of reach.
type Breaker = fn(&mut LockRules);

#[test]
fn a_number_the_rules_cannot_hold_is_refused_and_changes_nothing() {
    let cases: [(&str, Breaker, &str); 9] = [
        (
            "contract margin",
            |rules| rules.daily_loss.contract_margin_points = Decimal::ZERO,
            "the contract margin must be above 0 pts, not 0",
        ),
        (
            "last contract margin",
            |rules| rules.daily_loss.final_contract_points = Decimal::ZERO,
            "the last contract margin must be above 0 pts, not 0",
        ),
        (
            "last contract margin over a contract's",
            |rules| rules.daily_loss.final_contract_points = Decimal::from(300),
            "the last contract margin must be at most the contract margin of 250 pts, not 300",
        ),
        (
            "overshoot",
            |rules| rules.auto_flatten.overshoot_points = Decimal::NEGATIVE_ONE,
            "the auto-flatten overshoot must be 0 pts or more, not -1",
        ),
        (
            "size",
            |rules| rules.max_size.contracts = Decimal::ZERO,
            "the max size must be above 0 contracts, not 0",
        ),
        (
            "limit",
            |rules| rules.daily_loss.limit_points = Decimal::from(-5),
            "the day loss limit must be above 0 pts, not -5",
        ),
        (
            "stop",
            |rules| rules.stop.max_points_per_contract = Decimal::ZERO,
            "the stop distance must be above 0 pts, not 0",
        ),
        (
            "losses",
            |rules| rules.pause.after_losses = 0,
            "the losses before a pause must be at least 1",
        ),
        (
            "minutes",
            |rules| rules.pause.minutes = 0,
            "the pause minutes must be at least 1",
        ),
    ];
    for (name, break_it, sentence) in cases {
        let mut lock = lock_on(LockRules::default());
        let mut rules = profile();
        break_it(&mut rules);
        assert_eq!(lock.set_rules(rules), Err(sentence.to_owned()), "{name}");
        assert_eq!(lock.report().next_rules, None, "{name}: nothing wanted");
        assert_eq!(lock.take_rules_changed(), None, "{name}: nothing to save");
    }
}

#[test]
fn the_host_saves_an_edit_once_and_a_restart_reads_it() {
    let dir = ScratchDir::new("trading-lock-edit");
    let rules_path = dir.path().join(store::RULES_FILE);
    let day_path = dir.path().join(store::DAY_FILE);
    let hosted = store::HostedLock::open(rules_path.clone(), day_path.clone());
    hosted.handle.tell(OPEN_MS, today());
    hosted.handle.set_rules(profile()).expect("valid rules");
    hosted.save();
    assert_eq!(hosted.handle.take_rules_changed(), None, "saved once");
    hosted.handle.set_rules(profile()).expect("the same rules");
    assert_eq!(
        hosted.handle.take_rules_changed(),
        None,
        "the same rules change nothing"
    );

    let reopened = store::HostedLock::open(rules_path, day_path);
    reopened.handle.tell(at(1), today());
    let report = reopened.handle.report();
    assert_eq!(report.rules, LockRules::default(), "today's day resumed");
    assert_eq!(report.next_rules, Some(profile()), "the edit was kept");
}
