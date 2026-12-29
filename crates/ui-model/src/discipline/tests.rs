//! The form and the banner over a real lock, whose day is its saved day file.

use quantick_control_handlers::built_in::TRADING_LOCK;
use quantick_engine::civil::CivilDate;
use quantick_paper::trading_lock::{
    ClockTime, LockDay, LockHandle, LockMode, LockRule, LockRules, Preset, RULE_FIELDS, TradingLock,
};

use super::*;
use crate::error::ModelError;
use crate::lamps::lamps_tests::lamp_of;
use quantick_paper::plugin_api::top_bar::Tone;

/// 09:00 at -03:00 on 2026-12-03.
pub(crate) const OPEN_MS: i64 = 1_764_763_200_000;

/// The lock on 2026-12-03 under `rules`, SIM's day as `sim` (its table in
/// the lock's day file), asked at the open.
pub(crate) fn lock(rules: &LockRules, sim: &str) -> LockHandle {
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
    let report = lock.report();
    assert_eq!(report.rules, wanted, "a quiet day takes the edit today");
    assert_eq!(report.next_rules, None);
    assert_eq!(
        RulesForm::new(&wanted).rules(),
        Ok(wanted),
        "a draft reads back"
    );
}

/// A name of the plugin's that the lock does not know would leave a rule or a
/// value out of the window without a word.
#[test]
fn every_name_in_the_plugins_rows_is_one_the_form_keeps() {
    let mut form = RulesForm::new(&LockRules::default());
    let rows = form.rows();
    assert_eq!(rows.len(), TRADING_LOCK.settings.len());
    for part in rows.iter().flat_map(|row| row.row.parts) {
        let known = match *part {
            Part::Words(_) => true,
            Part::Number(key) => RULE_FIELDS.iter().any(|field| field.key == key),
            Part::Choice(key) => key == "daily_loss.basis",
            Part::Flag(key, _) => form.flag_mut(key).is_some(),
        };
        assert!(known, "{part:?}");
    }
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
         home/trading-lock.toml: bad. From tomorrow every rule is off until you \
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

#[test]
fn the_banner_names_a_close_from_before_a_restart_that_was_not_confirmed() {
    let mut report = lock(&LockRules::default(), "").report();
    assert_eq!(UnreadableBanner::of(&report), None);
    report.unconfirmed_closes = vec!["REAL: one".to_owned(), "DEMO: two".to_owned()];
    let banner = UnreadableBanner::of(&report).expect("a banner");
    let headline = unreadable::CLOSE_UNCONFIRMED;
    assert_eq!(banner.text, format!("{headline}\nREAL: one.\nDEMO: two."));
    assert!(!banner.restore);
}

#[test]
fn the_banner_names_a_section_whose_symbol_a_family_holds_and_where_to_change_it() {
    use quantick_paper::trading_lock::AssetMove;
    let mut rules = LockRules::default();
    rules.assets.insert("WINFUT".into(), LockRules::default());
    let lock = lock(&rules, "");
    assert_eq!(UnreadableBanner::read(&lock), None);
    let to = AssetMove::from((vec!["WIN*".to_owned()], false));
    lock.tell_moves([("WINFUT".to_owned(), to)]);
    let banner = UnreadableBanner::read(&lock).expect("a banner");
    assert_eq!(
        banner.text,
        format!(
            "{}\n[assets.WINFUT] no longer applies: WINFUT is part of WIN* now, under the rules \
             shared by all. Rename every heading of it: [assets.WINFUT] becomes \
             [assets.\"WIN*\"], and one with more after the name keeps that part.\n{}",
            unreadable::SECTION_MOVED,
            unreadable::SECTION_EDIT
        )
    );
    assert!(!banner.restore);
}

/// A lock that should be on and cannot answer: the lamp is locked though no
/// rule is known, and the banner says why and what to do.
#[test]
fn a_lock_that_cannot_answer_is_locked_on_the_lamp_and_said_by_the_banner() {
    let home = crate::scratch::ScratchDir::new("discipline-no-answer");
    let rules = home.path().join("trading-lock.toml");
    std::fs::write(&rules, "[max_size]\nenabled = \"yes\"\n").expect("damaged");
    let hosted = quantick_paper::trading_lock::store::HostedLock::open(
        rules.clone(),
        home.path().join("trading-lock-day.toml"),
    );
    let date = CivilDate::from_ymd(2026, 12, 3);
    hosted.handle.tell(OPEN_MS, date, ClockTime::hm(9, 0));

    let lamp = lamp_of(&hosted.handle.report(), "").expect("a lamp");
    assert_eq!((lamp.tone, &*lamp.word), (Tone::Stop, "LOCKED"));
    let why = "our trading lock should be on, but its rules file cannot be read - no new \
               entries; closing and reducing work. Save the rules again in the lock settings";
    assert_eq!(lamp.hover, format!("y{why}"));
    let card = lamp.card.expect("a card");
    assert_eq!(card.rows[2].value, "no entries");
    assert_eq!(card.rows[2].detail, "the lock cannot answer");
    assert_eq!(card.lines[0], "SIM  day 0 - locked");

    let banner = UnreadableBanner::read(&hosted.handle).expect("a banner");
    let text = format!("{}\nY{why}.\n{}: ", unreadable::NO_ENTRIES, rules.display());
    assert!(banner.text.starts_with(&text), "{}", banner.text);
    assert!(!banner.text.contains("No order is blocked"));
}
