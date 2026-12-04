//! The trader's edit, on the 2026-12-03 fixture: presets hold the approved
//! numbers, an edit applies today while the day is quiet and waits for the
//! next session date from its first activity, whichever way it goes,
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

/// What happened today before the edit, and whether it is still quiet.
type Activity = (&'static str, fn(&mut LockDay), bool);

#[test]
fn an_edit_applies_today_until_the_days_first_activity() {
    let cases: [Activity; 6] = [
        ("nothing yet", |_| {}, true),
        (
            "a flat close on REAL",
            |day| close_on(day, "real", 0),
            false,
        ),
        (
            "a winning close on DEMO",
            |day| close_on(day, "demo", 300),
            false,
        ),
        (
            "a losing run on SIM",
            |day| close_on(day, "sim", -100),
            false,
        ),
        (
            "a fired auto-flatten",
            |day| {
                day.routes.entry("sim".to_owned()).or_default().flattened = Some(Flattened {
                    at_ms: OPEN_MS,
                    loss_points: Decimal::from(1100),
                });
            },
            false,
        ),
        (
            "a pause standing",
            |day| {
                day.routes
                    .entry("real".to_owned())
                    .or_default()
                    .pause_until_ms = Some(at(10));
            },
            false,
        ),
    ];
    let three = flat_entry(3, Some(100));
    for (name, happen, quiet) in cases {
        let mut before = lock_on(LockRules::default());
        happen(before.day.as_mut().expect("today was told"));
        let day = before.day.clone().expect("today was told");
        // At the edit, and when the app starts on the saved day.
        let mut edited = TradingLock::new(LockRules::default(), Some(day.clone()));
        edited.tell(at(30), today());
        edited.set_rules(profile()).expect("valid rules");
        let mut loaded = TradingLock::new(profile(), Some(day));
        loaded.tell(at(30), today());
        for (door, mut lock) in [("edit", edited), ("load", loaded)] {
            let report = lock.report();
            let (rules, next, when) = if quiet {
                (profile(), None, EditTakesEffect::Today)
            } else {
                (
                    LockRules::default(),
                    Some(profile()),
                    EditTakesEffect::NextSession,
                )
            };
            assert_eq!(report.rules, rules, "{name} at the {door}: today's rules");
            assert_eq!(report.next_rules, next, "{name} at the {door}");
            assert_eq!(report.edit_takes_effect, when, "{name} at the {door}");
            let saved = lock.take_changed().map(|day| day.rules);
            assert_eq!(saved, quiet.then(profile), "{name} at the {door}: saved");
            if quiet {
                let three = seen(&lock.judge(Route::Sim, Some(&three)));
                assert_eq!(three, Trim(MaxSize), "{name} at the {door}: today");
            }
            lock.tell(at(30), tomorrow());
            assert_eq!(lock.report().rules, profile(), "{name}: the next session");
        }
    }
}

fn close_on(day: &mut LockDay, route: &str, pnl: i64) {
    let mut lock = TradingLock::new(LockRules::default(), Some(day.clone()));
    lock.tell(at(5), today());
    let route = ROUTES
        .into_iter()
        .find(|kind| kind.id() == route)
        .expect("a route");
    lock.record_close(route, &closed(at(1), 1, pnl));
    *day = lock.day.expect("today was told");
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
    assert_eq!(report.rules, profile(), "the quiet day took the edit");
    assert_eq!(report.next_rules, None, "nothing waits");
}
