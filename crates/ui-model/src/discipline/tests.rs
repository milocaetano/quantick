//! The signal, the card and the form, read from the lock's own report: each
//! day is the lock's saved day file, so the figures are the lock's.

use quantick_engine::civil::CivilDate;
use quantick_paper::trading_lock::{
    ClockTime, LockDay, LockHandle, LockMode, LockRule, LockRules, Preset, TradingLock,
};

use super::*;
use crate::error::ModelError;

/// 09:00 at -03:00 on 2026-12-03.
const OPEN_MS: i64 = 1_764_763_200_000;

/// The lock on 2026-12-03 under `rules`, SIM's day as `sim` (its table in
/// the lock's day file), asked at the open.
fn lock(rules: &LockRules, sim: &str) -> LockHandle {
    let day = LockDay {
        session_date: "2026-12-03".to_owned(),
        rules: rules.clone(),
        routes: [(
            "sim".to_owned(),
            toml::from_str(sim).expect("a route's day"),
        )]
        .into(),
        killed: false,
    };
    let lock = LockHandle::new(TradingLock::new(rules.clone(), Some(day)));
    lock.tell(
        OPEN_MS,
        CivilDate::from_ymd(2026, 12, 3),
        ClockTime::hm(9, 0),
    );
    lock
}

/// The trader's own set, as the app answers it.
fn set(lock: &LockHandle, rules: LockRules) -> Result<(), ModelError> {
    lock.set_rules(rules)
        .map_err(|error| ModelError::invalid(error.to_string()))
}

fn view(rules: &LockRules, sim: &str) -> Option<DayView> {
    DayView::of(&lock(rules, sim).report(), "sim", "")
}

/// A day's name, rules and SIM table, then the signal's tone, label, fill
/// and figures.
type Case<'a> = (
    &'a str,
    &'a LockRules,
    &'a str,
    Tone,
    &'a str,
    Option<f32>,
    &'a str,
);

#[test]
fn the_signal_follows_the_day_through_its_four_states() {
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let warn = Preset::Standard.rules(LockMode::Warn);
    let pause = format!("losing_streak = 0\npause_until_ms = {}", OPEN_MS + 161_000);
    let locked =
        "net_points = \"-1240\"\nlocked = \"day loss -1240 passed your limit of -1200 pts\"";
    let both = format!("{locked}\n{pause}");
    let cases: [Case<'_>; 7] = [
        (
            "calm",
            &standard,
            "net_points = \"-300\"",
            Tone::Calm,
            "DAY",
            Some(0.3),
            "-300 / -1000",
        ),
        (
            "untouched",
            &standard,
            "",
            Tone::Calm,
            "DAY",
            Some(0.0),
            "0 / -1000",
        ),
        (
            "near",
            &standard,
            "net_points = \"-900\"",
            Tone::Near,
            "DAY",
            Some(0.9),
            "-900 / -1000",
        ),
        (
            "pause",
            &standard,
            &pause,
            Tone::Pause,
            "PAUSE 02:41",
            Some(0.0),
            "0 / -1000",
        ),
        (
            "locked",
            &standard,
            locked,
            Tone::Locked,
            "LOCKED",
            None,
            "day -1240 / -1000",
        ),
        (
            "locked while a pause runs",
            &standard,
            &both,
            Tone::Locked,
            "LOCKED",
            None,
            "day -1240 / -1000",
        ),
        (
            "warned",
            &warn,
            locked,
            Tone::Locked,
            "WARNING",
            None,
            "day -1240 / -1000",
        ),
    ];
    for (name, rules, sim, tone, label, fill, figures) in cases {
        let signal = view(rules, sim).expect("a rule is on").signal;
        assert_eq!(signal.tone, tone, "{name}");
        assert_eq!(signal.label, label, "{name}");
        assert_eq!(signal.fill, fill, "{name}");
        assert_eq!(signal.figures, figures, "{name}");
    }
}

#[test]
fn the_signal_hides_only_while_every_rule_is_off_today_and_next() {
    let off = LockRules::default();
    assert_eq!(view(&off, ""), None);

    let edited = lock(&off, "net_points = \"120\"");
    edited
        .set_rules(Preset::Light.rules(LockMode::Refuse))
        .expect("valid rules");
    let shown = DayView::of(&edited.report(), "sim", "").expect("the next session has a rule");
    assert_eq!(shown.signal.tone, Tone::Calm);
    assert_eq!(shown.signal.figures, "day +120", "no limit in force today");
    assert!(shown.card.expect("rules on").note.starts_with(EDITED_NOTE));

    let mut size_only = LockRules::default();
    size_only.max_size.enabled = true;
    let signal = view(&size_only, "net_points = \"-50\"")
        .expect("shown")
        .signal;
    assert_eq!((signal.fill, signal.figures.as_str()), (None, "day -50"));
}

#[test]
fn the_card_says_the_day_rule_by_rule_and_every_route() {
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let card = view(
        &standard,
        "net_points = \"-1240\"\nlosing_streak = 1\nlocked = \"day loss -1240 passed your limit of -1200 pts\"",
    )
    .expect("shown")
    .card
    .expect("rules on");
    assert_eq!(card.route, "SIM");
    let rows: Vec<(&str, &str, &str)> = (card.rows.iter())
        .map(|row| (row.label, row.value.as_str(), row.detail.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Result", "-1240", "pts x contracts, today"),
            (
                "Day loss",
                "-1240 of -1000 pts",
                "0 pts left before the day locks - counted as net result"
            ),
            (
                "Size now",
                "no entries",
                "a rule stands against every entry"
            ),
            (
                "Stop",
                "required, at most 500 pts per contract",
                "an entry without one is refused"
            ),
            (
                "Pause after losses",
                "10 min after 2 losing positions",
                "none running"
            ),
            (
                "Losing run",
                "1 in a row",
                "losing closes in a row; a win or a pause starts it over"
            ),
            (
                "When a rule trips",
                "refuse the order",
                "a breach refuses the order whole"
            ),
        ]
    );
    assert_eq!(
        card.why.as_deref(),
        Some("day loss -1240 passed your limit of -1200 pts")
    );
    assert_eq!(
        card.routes,
        ["SIM  day -1240 - locked", "DEMO  day 0", "REAL  day 0"]
    );
    assert_eq!(card.note, NEXT_SESSION_NOTE);
}

#[test]
fn the_form_drafts_presets_and_numbers_and_saves_through_the_lock() {
    let lock = lock(&LockRules::default(), "");
    let mut form = RulesForm::new(&LockRules::default());
    assert_eq!(form.preset(), Some(Preset::Off));

    form.apply(Preset::Standard);
    assert_eq!(form.preset(), Some(Preset::Standard));
    use LockRule::{AutoFlatten, DailyLoss, MaxSize, Pause, Stop};
    let rows = form.rows();
    let on = rows.iter().filter(|row| row.enabled).map(|row| row.rule);
    assert!(
        on.eq([DailyLoss, AutoFlatten, MaxSize, Stop, Pause]),
        "no preset sets the cutoff"
    );
    *form.text_mut("max_size.contracts") = "3".to_owned();
    assert_eq!(form.preset(), None, "an edited number is custom");

    *form.text_mut("pause.minutes") = "ten".to_owned();
    assert!(!form.save(&lock, |rules| set(&lock, rules)));
    assert_eq!(
        form.error.as_deref(),
        Some("the pause minutes must be a whole number: 'ten'")
    );
    *form.text_mut("pause.minutes") = "0".to_owned();
    assert!(!form.save(&lock, |rules| set(&lock, rules)));
    assert!(form.error.is_some(), "the lock's own refusal");
    assert_eq!(lock.report().next_rules, None, "nothing kept");

    *form.text_mut("pause.minutes") = "10".to_owned();
    *form.text_mut("auto_flatten.overshoot_points") = "abc".to_owned();
    assert!(!form.save(&lock, |rules| set(&lock, rules)));
    assert_eq!(
        form.error.as_deref(),
        Some("the auto-flatten overshoot is not a number: 'abc'")
    );
    *form.text_mut("auto_flatten.overshoot_points") = "0".to_owned();
    *form.text_mut("daily_loss.contract_margin_points") = "200".to_owned();
    *form.text_mut("daily_loss.final_contract_points") = "50".to_owned();
    form.set_enabled(LockRule::Stop, false);
    form.set_enabled(LockRule::AutoFlatten, false);
    form.set_mode(LockMode::Warn);
    *form.text_mut("cutoff.at") = "11:30".to_owned();
    form.set_enabled(LockRule::Cutoff, true);
    *form
        .flag_mut("cutoff.when_last_trade_lost")
        .expect("a flag") = false;
    assert_eq!(form.flag_mut("pause.minutes"), None, "not a flag");
    assert!(
        form.save(&lock, |rules| set(&lock, rules)),
        "{:?}",
        form.error
    );
    let mut wanted = Preset::Standard.rules(LockMode::Warn);
    wanted.max_size.contracts = 3.into();
    wanted.stop.enabled = false;
    wanted.daily_loss.contract_margin_points = 200.into();
    wanted.daily_loss.final_contract_points = 50.into();
    wanted.auto_flatten.enabled = false;
    wanted.auto_flatten.overshoot_points = 0.into();
    wanted.cutoff.enabled = true;
    wanted.cutoff.at = ClockTime::hm(11, 30);
    wanted.cutoff.when_last_trade_lost = false;
    let mut report = lock.report();
    assert_eq!(report.rules, wanted, "a quiet day takes the edit today");
    assert_eq!(report.next_rules, None);
    let card = DayView::of(&report, "sim", "").expect("rules on");
    let card = card.card.expect("rules on");
    assert_eq!(card.note, TODAY_NOTE, "until the day's first trade");
    report.replay = true;
    let card = DayView::of(&report, "sim", "").and_then(|view| view.card);
    assert_eq!(card.expect("rules on").route, "SIM · replay");
    assert_eq!(
        RulesForm::new(&wanted).rules(),
        Ok(wanted),
        "a draft reads back"
    );
}

#[test]
fn the_banner_stands_only_while_the_rules_file_does_not_read() {
    let mut report = lock(&LockRules::default(), "").report();
    assert_eq!(
        UnreadableBanner::of(&report),
        None,
        "a file that reads, or none"
    );

    report.rules_file = quantick_paper::trading_lock::LockRulesState::Unreadable {
        path: "home/trading-lock.toml".to_owned(),
        reason: "TOML parse error at line 2, column 11: invalid type".to_owned(),
        last_good: true,
    };
    let banner = UnreadableBanner::of(&report).expect("a banner");
    assert_eq!(
        banner.text,
        "Trading lock is OFF — the rules file could not be read.\n\
         home/trading-lock.toml: TOML parse error at line 2, column 11: invalid type. \
         No order is blocked until you restore your last rules or save new ones."
    );
    assert!(banner.restore, "a copy is kept");

    if let quantick_paper::trading_lock::LockRulesState::Unreadable { last_good, .. } =
        &mut report.rules_file
    {
        *last_good = false;
    }
    let banner = UnreadableBanner::of(&report).expect("a banner");
    assert!(!banner.restore, "nothing to restore: only the settings");
    assert!(banner.text.ends_with("until you save new rules."));
}

#[test]
fn the_banner_says_when_todays_saved_rules_still_stand() {
    let mut report = lock(&Preset::Standard.rules(LockMode::Refuse), "").report();
    report.rules_file = quantick_paper::trading_lock::LockRulesState::Unreadable {
        path: "home/trading-lock.toml".to_owned(),
        reason: "bad".to_owned(),
        last_good: false,
    };
    let banner = UnreadableBanner::of(&report).expect("a banner");
    assert_eq!(
        banner.text,
        "Trading lock rules file could not be read — today's rules still stand.\n\
         home/trading-lock.toml: bad. From the next session every rule is off until you \
         save new rules."
    );
}

#[test]
fn two_unreadable_numbers_name_the_first_in_the_locks_table_order() {
    let mut form = RulesForm::new(&Preset::Standard.rules(LockMode::Refuse));
    *form.text_mut("stop.max_points_per_contract") = "x".to_owned();
    *form.text_mut("daily_loss.contract_margin_points") = "y".to_owned();
    assert_eq!(
        form.rules()
            .map_err(|error| error.to_string())
            .err()
            .as_deref(),
        Some("the contract margin is not a number: 'y'")
    );
}

#[test]
fn the_card_shows_the_accounts_asset_under_its_own_rules_and_a_traders_lock() {
    // Warn mode: the trader's own lock still refuses, so it reads LOCKED.
    let mut rules = LockRules {
        mode: LockMode::Warn,
        ..LockRules::default()
    };
    let mut btc = LockRules::default();
    btc.daily_loss.enabled = true;
    rules.assets.insert("BTC".to_owned(), btc);
    let lock = lock(&rules, "");
    lock.lock_now(quantick_paper::trading_lock::RouteAsset {
        route: quantick_paper::route::Route::Sim,
        asset: "WIN",
    })
    .expect("a date is told");
    // A tab showing BTC holds a seat there.
    let seat = lock.seat();
    seat.tell_open(
        quantick_paper::trading_lock::RouteAsset {
            route: quantick_paper::route::Route::Sim,
            asset: "BTC",
        },
        None,
    );
    let report = lock.report();
    let btc = DayView::of(&report, "sim", "BTC").expect("BTC's rules are on");
    let card = btc.card.expect("rules on");
    assert_eq!(card.route, "SIM BTC");
    assert_ne!(card.rows[1].value, "off", "BTC's day loss limit");
    let win = DayView::of(&report, "sim", "WIN").expect("locked by the trader");
    assert_eq!(
        (win.signal.tone, win.signal.label.as_str()),
        (Tone::Locked, "LOCKED")
    );
    let card = win.card.expect("rules on");
    assert!(card.why.is_some_and(|why| why.contains("you locked")));
    assert!(
        card.routes
            .iter()
            .any(|line| line.starts_with("SIM WIN") && line.ends_with("locked"))
    );
}

/// The kill switch stands over a day and over none, the day's own rows kept.
#[test]
fn the_kill_switch_takes_the_signal_with_or_without_a_day() {
    let kill = KillNotice {
        state: quantick_paper::route::KillState::Closing,
        status: "kill switch on · orders blocked · closing".to_owned(),
        sentence: "Kill switch on: orders are blocked.".to_owned(),
        row: None,
    };
    let mut day = view(&Preset::Standard.rules(LockMode::Refuse), "").expect("rules on");
    let card = day.card.as_mut().expect("a day");
    card.why = Some("The day is locked.".to_owned());
    assert_eq!(
        DayView::under_kill(Some(day.clone()), None),
        Some(day.clone())
    );
    assert_eq!(DayView::under_kill(None, None), None);
    for (before, rows) in [(Some(day), Some(7)), (None, None)] {
        let shown = DayView::under_kill(before, Some(&kill)).expect("on");
        let signal = shown.signal;
        assert_eq!((signal.tone, signal.fill), (Tone::Locked, None));
        assert_eq!(
            (&*signal.label, &*signal.figures),
            ("KILL SWITCH", "closing")
        );
        assert_eq!(signal.hover, kill.sentence);
        assert_eq!(shown.card.as_ref().map(|card| card.rows.len()), rows);
        let why = shown.card.and_then(|card| card.why);
        let both = "Kill switch on: orders are blocked. The day is locked.";
        assert_eq!(
            why.as_deref(),
            rows.map(|_| both),
            "the lock's reason stays"
        );
    }
}

/// Standard under edit, sent by `send`: whether it saved, the form after,
/// and the lock.
fn sent(
    send: impl FnOnce(&LockHandle, LockRules) -> Result<(), ModelError>,
) -> (bool, RulesForm, LockHandle) {
    let lock = lock(&LockRules::default(), "");
    let mut form = RulesForm::open(&lock);
    form.apply(Preset::Standard);
    *form.text_mut("max_size.contracts") = "7".to_owned();
    let mut calls = 0;
    let saved = form.save(&lock, |rules| {
        calls += 1;
        send(&lock, rules)
    });
    assert_eq!(calls, 1, "sent once, whatever the answer");
    (saved, form, lock)
}

#[test]
fn a_refused_save_keeps_what_was_typed_and_says_why_until_the_next_edit() {
    let (saved, form, lock) = sent(|_, _| Err(ModelError::host("the app said no")));
    assert!(!saved);
    assert_eq!(
        form.error.as_deref(),
        Some("Nothing was saved: the app said no")
    );
    assert_eq!(form.rules().unwrap().max_size.contracts, 7.into());
    assert_eq!(
        lock.report().wanted(),
        &LockRules::default(),
        "nothing kept"
    );

    let edits: [fn(&mut RulesForm); 5] = [
        |form| form.apply(Preset::Off),
        |form| form.set_enabled(LockRule::Stop, false),
        |form| form.set_basis(LossBasis::default()),
        |form| form.set_mode(LockMode::Warn),
        RulesForm::touched,
    ];
    for (row, edit) in edits.into_iter().enumerate() {
        let mut form = form.clone();
        edit(&mut form);
        assert_eq!((form.error, form.edited), (None, true), "edit {row}");
    }
}

#[test]
fn an_answer_that_did_not_read_shows_the_rules_the_lock_holds() {
    let (saved, form, lock) = sent(|lock, mut rules| {
        rules.max_size.contracts = 4.into();
        set(lock, rules)?;
        Err(ModelError::host("the answer does not decode"))
    });
    assert!(!saved, "the window stays, and says so");
    assert_eq!(form.error.as_deref(), Some(SAVE_UNREAD));
    assert_eq!(form.rules().as_ref(), Ok(lock.report().wanted()));
    assert_eq!(form.rules().unwrap().max_size.contracts, 4.into());
}

#[test]
fn a_restore_is_judged_by_the_lock_not_by_the_answer() {
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let restore = |lock: &LockHandle| set(lock, standard.clone());
    let unread = || Err(ModelError::host("the answer does not decode"));
    let lock = || lock(&LockRules::default(), "");
    let (done, refused, lost) = (lock(), lock(), lock());
    assert_eq!(Change::of(&done, || restore(&done)), Change::Done);
    let change = Change::of(&refused, || Err(ModelError::host("no")));
    assert_eq!(change, Change::Refused(ModelError::host("no")));
    let change = Change::of(&lost, || restore(&lost).and_then(|()| unread()));
    assert_eq!(change, Change::Unread);
}

#[test]
fn the_banner_says_what_the_disk_refused_and_what_a_restart_would_do() {
    let mut report = lock(&Preset::Standard.rules(LockMode::Refuse), "").report();
    report.not_saved.rules = Some("home/trading-lock.toml: Access is denied".to_owned());
    let banner = UnreadableBanner::of(&report).expect("a banner");
    assert_eq!(
        banner.text,
        "Trading lock rules are in use but not saved to disk — a restart would lose them.\nhome/trading-lock.toml: Access is denied.\nQuantick tries again when you \
         press Save in the lock settings, at the lock's next change, and when it closes."
    );
    assert!(!banner.restore, "nothing to restore: only the settings");

    report.next_rules = Some(LockRules::default());
    report.not_saved.day = Some("home/trading-lock-day.toml: Access is denied".to_owned());
    report.day_unread = Some("home/trading-lock-day.toml: in use".to_owned());
    report.day_disagreement = Some("one and the other differ".to_owned());
    let banner = UnreadableBanner::of(&report).expect("a banner");
    let starts: Vec<_> = banner.text.lines().step_by(2).collect();
    assert_eq!(
        starts,
        [
            unreadable::DAY_UNREAD,
            unreadable::DAY_DISAGREES,
            unreadable::NEXT_RULES_NOT_SAVED,
            unreadable::DAY_NOT_SAVED,
            unreadable::TRIED_AGAIN
        ]
    );
}

/// A lock that should be on and cannot answer: the signal is locked though no
/// rule is known, and the banner says why and what to do.
#[test]
fn a_lock_that_cannot_answer_is_locked_on_the_signal_and_said_by_the_banner() {
    let home = crate::scratch::ScratchDir::new("discipline-no-answer");
    let rules = home.path().join("trading-lock.toml");
    std::fs::write(&rules, "[max_size]\nenabled = \"yes\"\n").expect("damaged");
    let hosted = quantick_paper::trading_lock::store::HostedLock::open(
        rules.clone(),
        home.path().join("trading-lock-day.toml"),
    );
    let date = CivilDate::from_ymd(2026, 12, 3);
    hosted.handle.tell(OPEN_MS, date, ClockTime::hm(9, 0));

    let day = DayView::of(&hosted.handle.report(), "sim", "").expect("a signal");
    assert_eq!(
        (day.signal.tone, &*day.signal.label),
        (Tone::Locked, "LOCKED")
    );
    let why = "our trading lock should be on, but its rules file cannot be read - no new \
               entries; closing and reducing work. Save the rules again in the lock settings";
    assert_eq!(day.signal.hover, format!("y{why}"));
    let card = day.card.expect("a card");
    assert_eq!(card.rows[2].value, "no entries");
    assert_eq!(card.rows[2].detail, "the lock cannot answer");
    assert_eq!(card.routes[0], "SIM  day 0 - locked");

    let banner = UnreadableBanner::read(&hosted.handle).expect("a banner");
    let text = format!("{}\nY{why}.\n{}: ", unreadable::NO_ENTRIES, rules.display());
    assert!(banner.text.starts_with(&text), "{}", banner.text);
    assert!(!banner.text.contains("No order is blocked"));
}
