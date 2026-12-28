//! The trading lock on the day an installed plugin first declares a family:
//! the family starts its own day, judged by the shared rules, and what the
//! dated symbol lost stays with that symbol; what locked it holds the family too.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use quantick_engine::Side;
use quantick_engine::civil::parse_iso_date;
use quantick_paper::route::Route;
use quantick_paper::trading_lock::store::{DAY_FILE, HostedLock, RULES_FILE};
use quantick_paper::trading_lock::{Answer, AssetMove, ClockTime, LockRule, RouteAsset};
use quantick_stores::config::{AppConfig, ConfigSource, EMBEDDED_DEFAULT, parse_config_source};
use quantick_trading::ClosedTrade;
use rust_decimal::Decimal;

quantick_test_support::scratch!();

const MANIFEST: &str = include_str!("../../../plugins/cedro/plugin.toml");
/// 1200 points a day for every market, 300 for the one a section names.
const SHARED: &str = "[daily_loss]\nenabled = true\nlimit_points = \"1200\"\n";

fn rules(section: &str) -> String {
    format!("{SHARED}[assets.\"{section}\".daily_loss]\nenabled = true\nlimit_points = \"300\"\n")
}

/// The feeds with `manifest` installed.
fn config(manifest: &str) -> AppConfig {
    let no_additions = Path::new("no-added-symbols.toml");
    let mut config =
        parse_config_source(EMBEDDED_DEFAULT, &ConfigSource::Embedded, no_additions).unwrap();
    let home = ScratchDir::new("plugin-family-lock-plugins");
    let folder = home.join("plugins").join("installed");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("plugin.toml"), manifest).unwrap();
    let found = config.load_installed_plugins_from_home(Some(home.to_path_buf()));
    assert_eq!(found.len(), 1);
    config
}

/// The asset the lock is told for a chart, with `manifest` installed.
fn lock_asset(manifest: &str, feed: &str, symbol: &str) -> String {
    config(manifest).market_asset(feed, symbol)
}

/// `WINFUT` before and after the plugin declares its families.
fn dated_and_family() -> (String, String) {
    let lines = MANIFEST.lines();
    let silent: Vec<&str> = lines
        .filter(|line| !line.starts_with("asset_families"))
        .collect();
    let chart = |manifest: &str| lock_asset(manifest, "cedro-crystal", "WINFUT");
    let (dated, family) = (chart(&silent.join("\n")), chart(MANIFEST));
    assert_eq!((dated.as_str(), family.as_str()), ("WINFUT", "WIN*"));
    (dated, family)
}

/// The lock as a launch on `date` finds it.
fn launch(home: &Path, date: &str) -> HostedLock {
    let lock = HostedLock::open(home.join(RULES_FILE), home.join(DAY_FILE));
    let date = parse_iso_date(date).unwrap();
    lock.handle.tell(1_000, date, ClockTime::default());
    let config = config(MANIFEST);
    lock.handle.tell_moves(|asset| {
        let (families, still_used) = config.asset_moved(asset)?;
        Some(AssetMove {
            families,
            still_used,
        })
    });
    lock
}

fn on(asset: &str) -> RouteAsset<'_> {
    RouteAsset {
        route: Route::Real,
        asset,
    }
}

fn lose_400(lock: &HostedLock, asset: &str) {
    let [one, entry, exit] = [1, 1_000, 600].map(Decimal::from);
    let trade = ClosedTrade::new(Side::Buy, one, entry, exit, 0, 1);
    assert_eq!(trade.pnl_points, Decimal::from(-400));
    lock.handle.record_close(on(asset), &trade);
}

/// What stands against any entry on `asset`.
fn standing(lock: &HostedLock, asset: &str) -> Option<&'static str> {
    match lock.handle.judge(on(asset), None) {
        Answer::Pass => None,
        Answer::Refuse(refusal) => Some(refusal.rule.id),
        other => panic!("{asset}: {other:?}"),
    }
}

const DAY: &str = "2026-12-28";

#[test]
fn a_family_counts_its_own_day_under_the_shared_rules_and_the_dated_section_is_named() {
    let (dated, family) = dated_and_family();
    let home = ScratchDir::new("plugin-family-lock-day");
    std::fs::write(home.join(RULES_FILE), rules(&dated)).unwrap();
    let lock = launch(&home, DAY);
    let named = lock.handle.report().moved_sections;
    assert_eq!(named.len(), 1);
    assert_eq!(
        (&named[0].section, &named[0].use_instead),
        (&dated, &family)
    );

    lose_400(&lock, &family);
    assert_eq!(standing(&lock, &family), None, "not the dated 300");
    // The built-in feed's chart of the market spends the same allowance.
    let built_in = lock_asset(MANIFEST, "metatrader-b3", "WIN$N");
    lose_400(&lock, &built_in);
    lose_400(&lock, &built_in);
    let limit = Some(LockRule::DailyLoss.id());
    assert_eq!(standing(&lock, &family), limit);
    lock.save();
    assert_eq!(standing(&launch(&home, DAY), &family), limit, "restarted");
    let lock = launch(&home, "2026-12-29");
    assert_eq!(standing(&lock, &family), None, "a new session date");
}

#[test]
fn a_day_the_dated_symbol_ended_holds_the_family_until_the_next_date() {
    let (dated, family) = dated_and_family();
    let home = ScratchDir::new("plugin-family-lock-ended");
    std::fs::write(home.join(RULES_FILE), rules(&dated)).unwrap();
    let lock = launch(&home, DAY);
    lose_400(&lock, &dated);
    lock.save();
    let lock = launch(&home, DAY);
    for asset in [&dated, &family] {
        assert_eq!(standing(&lock, asset), Some(LockRule::DailyLoss.id()));
    }
    let lock = launch(&home, "2026-12-29");
    assert_eq!(standing(&lock, &family), None, "a new session date");
}

#[test]
fn a_section_written_for_the_family_judges_every_contract_of_it() {
    let (_, family) = dated_and_family();
    let home = ScratchDir::new("plugin-family-lock-section");
    std::fs::write(home.join(RULES_FILE), rules(&family)).unwrap();
    let lock = launch(&home, DAY);
    let contract = lock_asset(MANIFEST, "cedro-crystal", "WING27");
    lose_400(&lock, &contract);
    assert_eq!(standing(&lock, &family), Some(LockRule::DailyLoss.id()));
}

#[test]
fn the_traders_own_lock_and_the_kill_switch_hold_the_family() {
    let (dated, family) = dated_and_family();
    let shut: [fn(&HostedLock, &str); 2] = [
        |lock, dated| lock.handle.lock_now(on(dated)).unwrap(),
        |lock, _| lock.handle.trip_day().unwrap(),
    ];
    for shut in shut {
        let home = ScratchDir::new("plugin-family-lock-manual");
        let lock = launch(&home, DAY);
        shut(&lock, &dated);
        lock.save();
        let lock = launch(&home, DAY);
        for asset in [&dated, &family] {
            assert_eq!(standing(&lock, asset), Some(LockRule::Manual.id()));
        }
    }
}
