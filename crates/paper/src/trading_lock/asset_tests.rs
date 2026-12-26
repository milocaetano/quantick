//! Each asset keeps its own day and rules on a route: a WIN loss spends
//! nothing of BTC's, an asset's section replaces the shared rules for it,
//! and the trader's own lock stands on one route and asset for the day.
//! A day file from before assets still stands for every asset that date.

use super::*;

const WIN: RouteAsset<'static> = RouteAsset {
    route: Route::Real,
    asset: "WIN",
};
const BTC: RouteAsset<'static> = RouteAsset {
    route: Route::Real,
    asset: "BTC",
};

/// Two losing WIN positions on REAL under `rules`.
fn win_lost_twice(rules: LockRules) -> TradingLock {
    let mut lock = lock_on(rules);
    lock.record_close(WIN, &closed(at(0), 3, -700));
    lock.tell(at(10), today(), ClockTime::hm(9, 0));
    lock.record_close(WIN, &closed(at(5), 3, -700));
    lock
}

#[test]
fn a_loss_on_one_asset_locks_that_asset_only() {
    let mut cutoff = only(LockRule::Cutoff);
    cutoff.cutoff.at = ClockTime::hm(9, 0);
    let cases = [
        (
            "daily loss",
            loss_on(LossBasis::Net, 1200),
            Refuse(DailyLoss),
        ),
        ("pause after two losses", only(Pause), Refuse(Pause)),
        ("cutoff", cutoff, Refuse(LockRule::Cutoff)),
    ];
    for (name, rules, win) in cases {
        let lock = win_lost_twice(rules);
        assert_eq!(seen(&lock.judge(WIN, None)), win, "{name}: WIN");
        let entry = flat_entry(1, Some(100));
        assert_eq!(seen(&lock.judge(BTC, Some(&entry))), Pass, "{name}: BTC");
        let report = lock.report();
        let win = (report.routes.iter())
            .find(|view| view.route == "real" && view.asset.as_deref() == Some("WIN"))
            .unwrap_or_else(|| panic!("{name}: a REAL WIN row"));
        assert!(win.locked && win.why.is_some(), "{name}");
        let first = report.routes.iter().find(|view| view.route == "real");
        assert_eq!(first, Some(win), "{name}: a route's locked row comes first");
    }
}

#[test]
fn an_asset_section_replaces_the_shared_rules_and_switched_off_is_free() {
    let rules: LockRules = toml::from_str(
        "[daily_loss]\nenabled = true\nlimit_points = \"1200\"\n\
         [assets.BTC.daily_loss]\nenabled = true\nlimit_points = \"300\"\n\
         [assets.ETH]\nenabled = false\n",
    )
    .expect("a rules file with asset sections reads");
    rules.validate().expect("the sections are valid");
    let eth = RouteAsset {
        route: Route::Real,
        asset: "ETH",
    };
    let mut lock = lock_on(rules);
    for at_asset in [WIN, BTC, eth] {
        lock.record_close(at_asset, &closed(at(0), 1, -400));
    }
    lock.record_close(eth, &closed(at(1), 1, -9000));
    assert_eq!(seen(&lock.judge(BTC, None)), Refuse(DailyLoss), "BTC's 300");
    assert_eq!(
        seen(&lock.judge(WIN, None)),
        Pass,
        "WIN under the shared 1200"
    );
    let big = flat_entry(50, None);
    assert_eq!(seen(&lock.judge(eth, Some(&big))), Pass, "ETH is free");
    assert_eq!(lock.check_flatten(eth), None, "ETH never flattens");
}

#[test]
fn asset_sections_are_checked_and_an_agent_cannot_loosen_one_today() {
    let mut nested = LockRules::default();
    nested.assets.insert("WIN".into(), nested.clone());
    let inner = nested.clone();
    nested
        .assets
        .get_mut("WIN")
        .expect("set")
        .assets
        .insert("X".into(), inner);
    assert!(nested.validate().is_err(), "a section holds no sections");

    let mut today = loss_on(LossBasis::Net, 1200);
    today
        .assets
        .insert("BTC".into(), loss_on(LossBasis::Net, 300));
    let mut freed = today.clone();
    freed.assets.get_mut("BTC").expect("set").enabled = false;
    assert!(freed.loosens(&today), "switching an asset off loosens");
    assert!(!today.loosens(&freed), "switching one back on tightens");
}

#[test]
fn lock_now_refuses_that_asset_in_any_mode_and_survives_a_restart() {
    let dir = crate::scratch::ScratchDir::new("trading-lock-lock-now");
    let day_path = dir.path().join(store::DAY_FILE);
    let mut lock = TradingLock::new(LockRules::default(), None);
    assert!(lock.lock_now(WIN).is_err(), "no day before a date is told");
    lock.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    for bare in [
        Route::Sim.into(),
        RouteAsset {
            asset: "a:b",
            ..WIN
        },
    ] {
        assert!(lock.lock_now(bare).is_err(), "{bare:?} names no asset");
    }
    lock.lock_now(WIN).expect("locked");
    let day = lock.take_changed().expect("the lock is kept with the day");
    lock.lock_now(WIN).expect("again");
    assert_eq!(lock.take_changed(), None, "locking twice changes nothing");

    let text = toml::to_string(&day).expect("the day serializes");
    assert_eq!(toml::from_str::<LockDay>(&text).expect("reads back"), day);
    store::save_day(&day_path, &day).expect("saved");
    let warn = LockRules {
        mode: LockMode::Warn,
        ..LockRules::default()
    };
    let mut after = TradingLock::new(warn, store::read_day(&day_path).expect("reads"));
    after.tell(at(5), today(), ClockTime::hm(9, 0));
    after.set_rules(LockRules::default()).expect("an edit");
    let entry = flat_entry(1, None);
    let verdict = after.judge(WIN, Some(&entry));
    assert_eq!(seen(&verdict), Refuse(LockRule::Manual), "warn mode too");
    assert_eq!(seen(&after.judge(BTC, Some(&entry))), Pass);
    let report = after.report();
    let win = (report.routes.iter())
        .find(|view| view.asset.as_deref() == Some("WIN") && view.route == "real")
        .expect("a REAL WIN row");
    assert!(win.manual && win.locked);
    assert!(
        win.why
            .as_deref()
            .is_some_and(|why| why.contains("you locked"))
    );
    let wire = serde_json::to_value(win).expect("the row serializes");
    assert_eq!(
        wire["rule"],
        serde_json::Value::Null,
        "outside the v1 union"
    );
    after.tell(at(5), tomorrow(), ClockTime::hm(9, 0));
    assert_eq!(
        seen(&after.judge(WIN, Some(&entry))),
        Pass,
        "the next session"
    );
}

#[test]
fn a_day_from_before_assets_stands_for_every_asset_whichever_trades() {
    let old: LockDay = toml::from_str(
        "session_date = \"2026-12-03\"\n\
         [rules.daily_loss]\nenabled = true\nlimit_points = \"1200\"\n\
         [routes.real]\nnet_points = \"-1455\"\ngross_loss_points = \"1455\"\n\
         locked = \"day loss -1455 passed your limit of -1200 pts\"\n",
    )
    .expect("an old day file reads");
    let mut lock = TradingLock::new(LockRules::default(), Some(old));
    lock.tell(at(5), today(), ClockTime::hm(9, 0));
    for at_asset in [WIN, BTC, Route::Real.into()] {
        let verdict = seen(&lock.judge(at_asset, None));
        assert_eq!(verdict, Refuse(DailyLoss), "{at_asset:?}");
    }
    lock.record_close(BTC, &closed(at(6), 1, 10));
    lock.record_close(WIN, &closed(at(7), 1, 10));
    for at_asset in [WIN, BTC] {
        let verdict = seen(&lock.judge(at_asset, None));
        assert_eq!(verdict, Refuse(DailyLoss), "{at_asset:?} after closes");
    }
    let report = lock.report();
    let real: Vec<_> = (report.routes.iter())
        .filter(|view| view.route == "real")
        .collect();
    assert_eq!(real.len(), 3, "BTC, WIN and the route's own day");
    assert!(real.iter().all(|view| view.locked));
}

/// The mode is read by asset even while that section's rules are off: it
/// decides the risk per trade too. Before any day the rules wanted say it,
/// then today's.
#[test]
fn the_mode_is_the_assets_own_even_with_its_rules_off() {
    let win = LockRules {
        enabled: false,
        mode: LockMode::Warn,
        ..LockRules::default()
    };
    let rules = LockRules {
        assets: BTreeMap::from([("WIN".to_owned(), win)]),
        ..LockRules::default()
    };
    let before = TradingLock::new(rules.clone(), None);
    let today = lock_on(rules);
    for (row, lock) in [("before any day", &before), ("today", &today)] {
        assert_eq!(lock.mode("WIN"), LockMode::Warn, "{row}: WIN's own section");
        assert_eq!(
            lock.mode("BTC"),
            LockMode::Refuse,
            "{row}: the shared rules"
        );
    }
}
