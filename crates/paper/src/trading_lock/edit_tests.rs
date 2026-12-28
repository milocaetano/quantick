//! The trader's edit, on the 2026-12-03 fixture: presets hold the approved
//! numbers, an edit applies today while the day is quiet and every account
//! flat, and waits for the next session date otherwise, whichever way it goes,
//! a number the rules cannot hold is refused and changes nothing, and the
//! host saves the edited rules once. An agent may tighten today; its
//! loosening waits for the next session date even on a quiet day.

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

/// One account's seat at the lock while the edit is made.
#[derive(Clone, Copy)]
enum Seat {
    /// No account yet.
    None,
    /// Told it is flat.
    Flat,
    /// Told it holds a position on REAL at these open points.
    Holds(i64),
    /// Seated, never told yet: what it holds is unknown.
    Untold,
}

/// What happened today before the edit, the account's seat, and whether
/// the edit then applies today.
type Activity = (&'static str, fn(&mut LockDay), Seat, bool);

#[test]
fn an_edit_applies_today_only_while_quiet_and_flat() {
    let flattened = |day: &mut LockDay| {
        day.routes.entry("sim".to_owned()).or_default().flattened = Some(Flattened {
            at_ms: OPEN_MS,
            loss_points: Decimal::from(1100),
        });
    };
    let paused = |day: &mut LockDay| {
        day.routes
            .entry("real".to_owned())
            .or_default()
            .pause_until_ms = Some(at(10));
    };
    let cases: [Activity; 11] = [
        ("nothing yet", |_| {}, Seat::None, true),
        ("nothing yet, every seat flat", |_| {}, Seat::Flat, true),
        ("an open loss on REAL", |_| {}, Seat::Holds(-1050), false),
        ("an open gain on REAL", |_| {}, Seat::Holds(200), false),
        ("an unpriced position", |_| {}, Seat::Holds(0), false),
        ("a seat not told yet", |_| {}, Seat::Untold, false),
        (
            "a flat close on REAL",
            |day| close_on(day, "real", 0),
            Seat::Flat,
            false,
        ),
        (
            "a winning close on DEMO",
            |day| close_on(day, "demo", 300),
            Seat::Flat,
            false,
        ),
        (
            "a losing run on SIM",
            |day| close_on(day, "sim", -100),
            Seat::Flat,
            false,
        ),
        ("a fired auto-flatten", flattened, Seat::Flat, false),
        ("a pause standing", paused, Seat::Flat, false),
    ];
    let three = flat_entry(3, Some(100));
    for (name, happen, seat, quiet) in cases {
        let mut before = lock_on(LockRules::default());
        let mut day = before.take_changed().expect("today was told");
        happen(&mut day);
        // At the edit, and when the app starts on the saved day.
        let edited = LockHandle::new(TradingLock::new(LockRules::default(), Some(day.clone())));
        edited.tell(at(30), today(), ClockTime::hm(9, 0));
        let edited_seat = seated(&edited, seat);
        edited.set_rules(profile()).expect("valid rules");
        let loaded = LockHandle::new(TradingLock::new(profile(), Some(day)));
        let loaded_seat = seated(&loaded, seat);
        loaded.tell(at(30), today(), ClockTime::hm(9, 0));
        for (door, lock, _seat) in [("edit", edited, edited_seat), ("load", loaded, loaded_seat)] {
            // With no account at all, a load waits for the first seat.
            let applies = quiet && !(door == "load" && matches!(seat, Seat::None));
            let report = lock.report();
            let (rules, next) = if applies {
                (profile(), None)
            } else {
                (LockRules::default(), Some(profile()))
            };
            assert_eq!(report.rules, rules, "{name} at the {door}: today's rules");
            assert_eq!(report.next_rules, next, "{name} at the {door}");
            let saved = lock.take_changed().map(|day| day.rules);
            assert_eq!(saved, applies.then(profile), "{name} at the {door}: saved");
            if applies {
                assert_eq!(report.edit_takes_effect, EditTakesEffect::Today, "{name}");
                let three = seen(&lock.judge(Route::Sim, Some(&three)));
                assert_eq!(three, Trim(MaxSize), "{name} at the {door}: today");
            } else if door == "edit" {
                assert_eq!(
                    report.edit_takes_effect,
                    EditTakesEffect::NextSession,
                    "{name}"
                );
            }
            lock.tell(at(30), tomorrow(), ClockTime::hm(9, 0));
            assert_eq!(lock.report().rules, profile(), "{name}: the next session");
        }
    }
}

/// `lock`'s one account seat as `seat` says, kept alive by the caller.
fn seated(lock: &LockHandle, seat: Seat) -> Option<LockSeat> {
    let told = match seat {
        Seat::None => return None,
        Seat::Untold => return Some(lock.seat()),
        Seat::Flat => None,
        Seat::Holds(points) => Some(Decimal::from(points)),
    };
    let held = lock.seat();
    held.tell_open(Route::Real, told);
    Some(held)
}

fn close_on(day: &mut LockDay, route: &str, pnl: i64) {
    let mut lock = TradingLock::new(LockRules::default(), Some(day.clone()));
    lock.tell(at(5), today(), ClockTime::hm(9, 0));
    let route = ROUTES
        .into_iter()
        .find(|kind| kind.id() == route)
        .expect("a route");
    lock.record_close(route, &closed(at(1), 1, pnl));
    *day = lock.take_changed().expect("a close");
}
#[test]
fn a_loosening_edit_never_unlocks_today() {
    let mut lock = lock_on(loss_on(LossBasis::Net, 1200));
    lose_the_day(&mut lock);
    assert_eq!(seen(&lock.judge(Route::Sim, None)), Refuse(DailyLoss));

    lock.set_rules(Preset::Off.rules(LockMode::Refuse))
        .expect("valid rules");
    lock.tell(at(50), today(), ClockTime::hm(9, 0));
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Refuse(DailyLoss),
        "still locked today"
    );
    assert!(lock.report().routes[0].locked);

    lock.tell(at(50), tomorrow(), ClockTime::hm(9, 0));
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
    let cases: [(&str, Breaker, &str); 11] = [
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
            "a limit the day cannot be computed with",
            |rules| rules.daily_loss.limit_points = Decimal::MAX,
            "the day loss limit must be at most 1000000000000 pts, not 79228162514264337593543950335",
        ),
        (
            "an asset's own overshoot",
            |rules| {
                let mut win = LockRules::default();
                win.auto_flatten.overshoot_points = Decimal::MAX;
                rules.assets.insert("WIN".to_owned(), win);
            },
            "the auto-flatten overshoot must be at most 1000000000000 pts, not 79228162514264337593543950335",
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
        assert_eq!(
            lock.set_rules(rules),
            Err(PaperError::invalid(sentence)),
            "{name}"
        );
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
    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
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
    reopened.handle.tell(at(1), today(), ClockTime::hm(9, 0));
    let report = reopened.handle.report();
    assert_eq!(report.rules, profile(), "the quiet day took the edit");
    assert_eq!(report.next_rules, None, "nothing waits");
}

/// Changes one rule's switch or number.
type Change = fn(&mut LockRules);

#[test]
fn a_set_loosens_when_any_rule_on_today_relaxes() {
    let cases: [(&str, Change, bool); 22] = [
        ("the same rules", |_| {}, false),
        ("warn mode", |rules| rules.mode = LockMode::Warn, true),
        ("max size off", |rules| rules.max_size.enabled = false, true),
        (
            "max size raised",
            |rules| rules.max_size.contracts = Decimal::from(3),
            true,
        ),
        (
            "max size lowered",
            |rules| rules.max_size.contracts = Decimal::ONE,
            false,
        ),
        (
            "day limit off",
            |rules| rules.daily_loss.enabled = false,
            true,
        ),
        (
            "day limit raised",
            |rules| rules.daily_loss.limit_points = Decimal::from(1500),
            true,
        ),
        (
            "day limit lowered",
            |rules| rules.daily_loss.limit_points = Decimal::from(600),
            false,
        ),
        (
            "net to gross",
            |rules| rules.daily_loss.basis = LossBasis::Gross,
            false,
        ),
        (
            "net to peak",
            |rules| rules.daily_loss.basis = LossBasis::Peak,
            false,
        ),
        (
            "contract margin lowered",
            |rules| rules.daily_loss.contract_margin_points = Decimal::from(200),
            true,
        ),
        (
            "contract margin raised",
            |rules| rules.daily_loss.contract_margin_points = Decimal::from(300),
            false,
        ),
        (
            "last contract margin lowered",
            |rules| rules.daily_loss.final_contract_points = Decimal::from(50),
            true,
        ),
        (
            "auto-flatten off",
            |rules| rules.auto_flatten.enabled = false,
            true,
        ),
        (
            "overshoot raised",
            |rules| rules.auto_flatten.overshoot_points = Decimal::from(200),
            true,
        ),
        (
            "overshoot lowered",
            |rules| rules.auto_flatten.overshoot_points = Decimal::from(50),
            false,
        ),
        ("pause off", |rules| rules.pause.enabled = false, true),
        (
            "pause after more losses",
            |rules| rules.pause.after_losses = 3,
            true,
        ),
        ("pause shorter", |rules| rules.pause.minutes = 5, true),
        ("pause longer", |rules| rules.pause.minutes = 30, false),
        (
            "stop wider",
            |rules| rules.stop.max_points_per_contract = Decimal::from(600),
            true,
        ),
        (
            "stop tighter",
            |rules| rules.stop.max_points_per_contract = Decimal::from(400),
            false,
        ),
    ];
    for (name, change, loosens) in cases {
        let mut rules = profile();
        change(&mut rules);
        assert_eq!(rules.loosens(&profile()), loosens, "{name}");
    }
    let mut gross = profile();
    gross.daily_loss.basis = LossBasis::Gross;
    assert!(profile().loosens(&gross), "gross back to net loosens");
    let mut peak = profile();
    peak.daily_loss.basis = LossBasis::Peak;
    assert!(peak.loosens(&gross), "gross to peak loosens");
    assert!(!gross.loosens(&peak), "peak to gross tightens");
    assert!(
        !profile().loosens(&LockRules::default()),
        "switching rules on tightens"
    );
    let mut off_numbers = LockRules::default();
    off_numbers.stop.max_points_per_contract = Decimal::from(900);
    assert!(
        !off_numbers.loosens(&LockRules::default()),
        "a number of a rule off today relaxes nothing"
    );
    // The mode decides the risk per trade too, so it counts with rules off.
    let off = |mode| LockRules {
        enabled: false,
        mode,
        ..LockRules::default()
    };
    assert!(
        off(LockMode::Warn).loosens(&off(LockMode::Refuse)),
        "every rule off"
    );
    let section = |mode| LockRules {
        assets: BTreeMap::from([("WIN".to_owned(), off(mode))]),
        ..LockRules::default()
    };
    assert!(
        section(LockMode::Warn).loosens(&section(LockMode::Refuse)),
        "an asset's section off"
    );
    assert!(
        !off(LockMode::Refuse).loosens(&off(LockMode::Warn)),
        "back to refuse"
    );
}

#[test]
fn an_agent_tightens_today_but_its_loosening_waits_for_the_next_session() {
    let strict = Preset::Strict.rules(LockMode::Refuse);
    let off = Preset::Off.rules(LockMode::Refuse);
    let mut lock = lock_on(profile());

    lock.set_rules_by(strict.clone(), Actor::Agent)
        .expect("valid rules");
    let report = lock.report();
    assert_eq!(report.rules, strict, "an agent's tightening is today's");
    assert_eq!(report.edit_takes_effect, EditTakesEffect::Today);

    lock.set_rules_by(off.clone(), Actor::Agent)
        .expect("valid rules");
    let report = lock.edit_report();
    assert_eq!(report.rules, strict, "a quiet day keeps today's rules");
    assert_eq!(report.next_rules, Some(off.clone()), "the loosening waits");
    assert_eq!(report.edit_takes_effect, EditTakesEffect::NextSession);
    assert_eq!(
        lock.report().edit_takes_effect,
        EditTakesEffect::Today,
        "a read: on a quiet day an edit that does not loosen goes today"
    );
    assert_eq!(
        lock.take_changed().map(|day| day.rules),
        Some(strict.clone())
    );
    lock.tell(at(5), today(), ClockTime::hm(9, 0));
    assert_eq!(lock.report().rules, strict, "a later tick adopts nothing");

    lock.tell(at(5), tomorrow(), ClockTime::hm(9, 0));
    assert_eq!(lock.report().rules, off, "the next session starts with it");
}

#[test]
fn the_traders_loosening_on_a_quiet_day_applies_today_even_after_an_agents_waits() {
    let off = Preset::Off.rules(LockMode::Refuse);
    let light = Preset::Light.rules(LockMode::Refuse);
    let mut lock = lock_on(profile());
    lock.set_rules_by(off, Actor::Agent).expect("valid rules");
    assert_eq!(lock.report().rules, profile(), "the agent's waits");

    lock.set_rules_by(light.clone(), Actor::Trader)
        .expect("valid rules");
    let report = lock.report();
    assert_eq!(report.rules, light, "the trader's is today's");
    assert_eq!(report.next_rules, None);
    assert_eq!(report.edit_takes_effect, EditTakesEffect::Today);
}

#[test]
fn an_agents_waiting_loosening_survives_a_restart_on_the_same_quiet_day() {
    let dir = ScratchDir::new("trading-lock-agent-wait");
    let rules_path = dir.path().join(store::RULES_FILE);
    let day_path = dir.path().join(store::DAY_FILE);
    let hosted = store::HostedLock::open(rules_path.clone(), day_path.clone());
    hosted.handle.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    hosted.handle.set_rules(profile()).expect("valid rules");
    let off = Preset::Off.rules(LockMode::Refuse);
    (hosted.handle.set_rules_by(off.clone(), Actor::Agent)).expect("valid rules");
    hosted.save();

    let reopened = store::HostedLock::open(rules_path, day_path);
    // A seat told flat: what lets a quiet day adopt the rules wanted.
    let seat = reopened.handle.seat();
    seat.tell_open(Route::Sim, None);
    reopened.handle.tell(at(1), today(), ClockTime::hm(9, 0));
    let report = reopened.handle.report();
    assert_eq!(report.rules, profile(), "the quiet day adopts nothing");
    assert_eq!(report.next_rules, Some(off.clone()));
    reopened.handle.tell(at(1), tomorrow(), ClockTime::hm(9, 0));
    assert_eq!(reopened.handle.report().rules, off, "the next session");
}

#[test]
fn before_any_date_an_agent_may_tighten_but_not_loosen_the_first_days_rules() {
    // No day at all, or one saved on an earlier date: neither lets the
    // agent's loosening start the day the first tell opens.
    let mut yesterday = lock_on(profile());
    let saved = yesterday.take_changed().expect("the day told");
    for (name, day) in [("no day", None), ("a day saved earlier", Some(saved))] {
        let mut lock = TradingLock::new(profile(), day);
        let refused = lock.set_rules_by(Preset::Off.rules(LockMode::Refuse), Actor::Agent);
        assert_eq!(
            refused,
            Err(PaperError::refused(
                "no session date is told yet - an agent's loosening waits for one"
            )),
            "{name}"
        );
        let strict = Preset::Strict.rules(LockMode::Refuse);
        lock.set_rules_by(strict.clone(), Actor::Agent)
            .expect("a tightening goes");
        lock.tell(OPEN_MS, tomorrow(), ClockTime::hm(9, 0));
        assert_eq!(lock.report().rules, strict, "{name}");
    }
}

#[test]
fn an_edit_is_todays_only_on_a_dated_quiet_day_with_a_seat() {
    let lock = LockHandle::new(TradingLock::new(profile(), None));
    assert_eq!(lock.edit_day(), EditDay::default(), "no date is told");
    lock.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    let date = Some("2026-12-03".to_owned());
    let day = |takes_edits| EditDay {
        date: date.clone(),
        takes_edits,
    };
    assert_eq!(lock.edit_day(), day(false), "nobody told what it holds");
    let _seat = seated(&lock, Seat::Flat);
    assert_eq!(lock.edit_day(), day(true));
    let market = RouteAsset {
        route: Route::Sim,
        asset: "WIN",
    };
    lock.lock_now(market).expect("a date is told");
    assert_eq!(lock.edit_day(), day(false), "locked");
    lock.tell(OPEN_MS, tomorrow(), ClockTime::hm(9, 0));
    let next = lock.edit_day();
    assert_eq!(next.date.as_deref(), Some("2026-12-04"));
    assert!(next.takes_edits, "the next date is open again");
}
