#![allow(clippy::expect_used, clippy::panic)]

use quantick_engine::Side;
use quantick_engine::Trade;
use quantick_trading::{Bracket, ClosedTrade, TradeMode};
use rust_decimal::Decimal;

use super::super::lock_tests::env;
use super::*;
use crate::plugin_api::Answer;
use crate::route::Actor;
use crate::scratch::ScratchDir;
use crate::trading_lock::{LockReport, LockRules, RouteAsset, TradingLock, store};

const MINUTE: i64 = 60_000;
/// 09:00 at -03:00 on 2025-12-03.
const OPEN: i64 = 1_764_763_200_000;
const HOME: TzOffset = TzOffset::new(-180);
/// When the live day is told, months later.
const LIVE: i64 = OPEN + 200 * 1_440 * MINUTE;

fn print(at: i64, price: i64) -> Trade {
    Trade {
        agg_id: 0,
        timestamp_ms: at,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// Two losing closes pause entries for 15 minutes.
fn pausing() -> LockRules {
    let mut rules = LockRules::default();
    rules.pause.enabled = true;
    rules.pause.minutes = 15;
    rules
}

fn tell(lock: &LockHandle, now_ms: i64) {
    let (date, time) = (
        CivilDate::from_ms(now_ms, HOME),
        ClockTime::from_ms(now_ms, HOME),
    );
    lock.tell(now_ms, date, time);
}

fn host(rules: LockRules) -> LockHandle {
    let lock = LockHandle::new(TradingLock::new(rules, None));
    tell(&lock, LIVE);
    let _ = lock.take_changed();
    lock
}

/// A chart in `dir` answering to `host`, its source `source`.
fn chart(dir: &ScratchDir, host: &LockHandle, source: SessionSource) -> PaperAccount {
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("WINZ26");
    account.set_session_source(source);
    account.set_lock_zone(HOME);
    account.set_trading_lock(host.clone());
    account.set_lock_asset("WIN");
    account
}

fn buy(account: &mut PaperAccount) -> bool {
    let price = account.mark_price().unwrap_or_default();
    account.market(Side::Buy, price, Bracket::none(), &env(1))
}

/// A round trip from `at` on that loses `points`, over in two seconds.
fn lose(account: &mut PaperAccount, at: i64, points: i64) {
    account.on_trade(&print(at, 1000));
    assert!(buy(account), "nothing stands yet");
    account.on_trade(&print(at + 1_000, 1000));
    account.on_trade(&print(at + 1_500, 1000 - points));
    account.flatten();
    account.on_trade(&print(at + 2_000, 1000 - points));
    assert!(account.is_flat());
}

/// The report of the lock `account` answers to, and its simulator's row.
fn day(account: &PaperAccount) -> (LockReport, String, Option<i64>) {
    let report = account.trading_lock().expect("one is set").report();
    let row = (report.routes.iter()).find(|row| row.route == "sim" && row.asset.is_some());
    let row = row.expect("the chart's own").clone();
    (report, row.result_points, row.pause_left_ms)
}

#[test]
fn a_pause_in_a_recording_lasts_its_minutes_of_market_time() {
    let dir = ScratchDir::new("replay-pause");
    let host = host(pausing());
    let mut account = chart(&dir, &host, SessionSource::Replay);
    let live = host.report();
    lose(&mut account, OPEN, 10);
    lose(&mut account, OPEN + MINUTE, 10);
    let (report, result, left) = day(&account);
    assert!(report.replay);
    assert_eq!(report.session_date.as_deref(), Some("2025-12-03"));
    assert_eq!((result.as_str(), left), ("-20", Some(15 * MINUTE)));
    // The machine's clock goes on; a paused recording prints nothing.
    tell(&host, LIVE + 60 * MINUTE);
    account.set_trading_lock(host.clone());
    assert_eq!(day(&account).2, Some(15 * MINUTE));
    let until = OPEN + MINUTE + 2_000 + 15 * MINUTE;
    account.on_trade(&print(until - 1, 990));
    assert!(!buy(&mut account), "a millisecond short");
    account.on_trade(&print(until, 990));
    assert!(buy(&mut account), "over");
    assert_eq!(host.report().routes, live.routes);
    assert_eq!(host.take_changed(), None, "nothing to save");
}

/// A name, where each jump lands and the pause left after the last.
type Jump<'a> = (&'a str, &'a [Option<i64>], Option<i64>);

#[test]
fn a_jump_back_starts_the_day_again_and_a_jump_ahead_goes_on_with_it() {
    let last = OPEN + MINUTE + 2_000;
    // Where each jump lands; `None` before the first print.
    let rows: [Jump<'_>; 5] = [
        ("ahead", &[Some(last + 5 * MINUTE)], Some(10 * MINUTE)),
        ("to the same print", &[Some(last)], Some(15 * MINUTE)),
        ("back", &[Some(last - 1)], None),
        ("to the start", &[None], None),
        (
            "to the start, then ahead",
            &[None, Some(last + 5 * MINUTE)],
            None,
        ),
    ];
    for (name, jumps, left) in rows {
        let dir = ScratchDir::new("replay-jump");
        let host = host(pausing());
        let mut account = chart(&dir, &host, SessionSource::Replay);
        lose(&mut account, OPEN, 10);
        lose(&mut account, OPEN + MINUTE, 10);
        for landed in jumps {
            account.reset_timeline();
            if let Some(at) = landed {
                account.seed(&print(*at, 990));
            }
        }
        let (_, result, paused) = day(&account);
        assert_eq!(paused, left, "{name}");
        assert_eq!(result, if left.is_some() { "-20" } else { "0" }, "{name}");
        // What plays on from there: a jump to the start tells the first print.
        let next = jumps[jumps.len() - 1].unwrap_or(OPEN);
        account.on_trade(&print(next + MINUTE, 990));
        assert_eq!(buy(&mut account), left.is_none(), "{name}");
    }
}

/// Before the first print nothing was traded, whatever time that print has.
#[test]
fn a_restart_at_the_first_print_starts_the_day_again() {
    let dir = ScratchDir::new("replay-restart");
    let host = host(LockRules::default());
    let mut account = chart(&dir, &host, SessionSource::Replay);
    account.on_trade(&print(OPEN, 1000));
    let lock = account.trading_lock().expect("one").clone();
    lock.lock_now(account.lock_at()).expect("told");
    assert!(!buy(&mut account));
    account.reset_timeline();
    account.on_trade(&print(OPEN, 1000));
    assert!(buy(&mut account));
}

/// The close a jump forces is the day's it leaves.
#[test]
fn what_a_jump_closes_counts_before_it() {
    for (name, landed, result) in [("back", OPEN, "0"), ("ahead", OPEN + 9 * MINUTE, "-10")] {
        let dir = ScratchDir::new("replay-forced");
        let host = host(pausing());
        let mut account = chart(&dir, &host, SessionSource::Replay);
        account.on_trade(&print(OPEN + MINUTE, 1000));
        assert!(buy(&mut account));
        account.on_trade(&print(OPEN + MINUTE + 1, 1000));
        account.on_trade(&print(OPEN + MINUTE + 2, 990));
        assert!(account.reset_timeline().had_position);
        account.seed(&print(landed, 990));
        let (report, net, _) = day(&account);
        assert_eq!(net, result, "{name}");
        let open = report.routes.iter().map(|row| row.open_points.as_str());
        assert!(open.into_iter().all(|open| open == "0"), "{name}: closed");
    }
}

/// While a broker is shown a reset leaves the simulator its live price, so an
/// order can go on it before the recording's first print.
#[test]
fn an_order_before_the_first_print_answers_to_the_rules() {
    let dir = ScratchDir::new("replay-unplayed");
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::TEN;
    let host = host(rules);
    let mut account = chart(&dir, &host, SessionSource::Live);
    account.on_trade(&print(LIVE, 1000));
    let (venue, _script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    let _ = account.reset_timeline();
    account.set_session_source(SessionSource::Replay);
    let _ = account.reset_timeline();
    account.park_broker();
    assert_eq!(account.mark_price(), Some(Decimal::from(1000)));
    assert!(!buy(&mut account), "it carries no stop");
    let stop = Bracket::whole(Some(Decimal::from(995)), None);
    assert!(account.market(Side::Buy, Decimal::from(1000), stop, &env(1)));
}

#[test]
fn the_live_day_and_two_recordings_do_not_touch_each_other() {
    use SessionSource::{Live, Replay};
    let sources = [Live, Replay, Replay];
    for tripped in 0..sources.len() {
        let dir = ScratchDir::new("replay-apart");
        let host = host(pausing());
        let mut charts = sources.map(|source| chart(&dir, &host, source));
        let lock = charts[tripped].trading_lock().expect("one").clone();
        for chart in &mut charts {
            chart.on_trade(&print(OPEN, 1000));
        }
        let at = charts[tripped].lock_at();
        let (route, asset) = (at.route, at.asset.to_owned());
        lock.lock_now(crate::trading_lock::RouteAsset {
            route,
            asset: &asset,
        })
        .expect("a date is told");
        for (n, chart) in charts.iter_mut().enumerate() {
            assert_eq!(buy(chart), n != tripped, "chart {n}, {tripped} is locked");
        }
        let saved = host.take_changed().is_some();
        assert_eq!(saved, tripped == 0, "only the live day is saved");
    }
}

/// A broker's closes are the live day's wherever its venue sits.
#[test]
fn a_brokers_close_on_a_recordings_chart_counts_on_the_live_day() {
    let dir = ScratchDir::new("replay-broker");
    let host = host(pausing());
    let mut account = chart(&dir, &host, SessionSource::Replay);
    account.on_trade(&print(OPEN, 100));
    let price = Decimal::from(100);
    let trade = ClosedTrade {
        pnl_points: Decimal::from(-7),
        ..ClosedTrade::new(Side::Buy, Decimal::ONE, price, price, OPEN, OPEN + 1)
    };
    account.count_close(&trade, Some(TradeMode::Real));
    let net = |route: &str| {
        let rows = host.report().routes;
        let row = (rows.into_iter()).find(|row| row.route == route && row.asset.is_some());
        row.map(|row| row.result_points)
    };
    assert_eq!(net("real").as_deref(), Some("-7"));
    account.count_close(&trade, None);
    assert_eq!(net("sim").as_deref(), Some("0"));
    assert_eq!(day(&account).1, "-7", "the simulator's is the recording's");
}

/// The same tape again fires at the same millisecond, and flattens again.
#[test]
fn the_auto_flatten_goes_again_when_the_recording_is_played_again() {
    let dir = ScratchDir::new("replay-flatten");
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(20);
    rules.daily_loss.contract_margin_points = Decimal::ONE;
    rules.daily_loss.final_contract_points = Decimal::ONE;
    rules.auto_flatten.overshoot_points = Decimal::ONE;
    let host = host(rules);
    let mut account = chart(&dir, &host, SessionSource::Replay);
    for run in 1..=2 {
        account.on_trade(&print(OPEN, 1000));
        assert!(buy(&mut account), "run {run}");
        account.on_trade(&print(OPEN + 1_000, 1000));
        account.on_trade(&print(OPEN + 2_000, 970));
        account.on_trade(&print(OPEN + 3_000, 970));
        assert!(account.is_flat(), "run {run}: the lock closed it");
        assert!(!buy(&mut account), "run {run}: and the day is locked");
        account.reset_timeline();
    }
    assert_eq!(host.take_changed(), None);
}

#[test]
fn a_recording_is_judged_by_the_rules_as_the_trader_leaves_them() {
    let dir = ScratchDir::new("replay-rules");
    let host = host(pausing());
    let mut account = chart(&dir, &host, SessionSource::Replay);
    account.on_trade(&print(OPEN, 1000));
    let minutes = |account: &PaperAccount| day(account).0.rules.pause.minutes;
    let mut edited = pausing();
    edited.pause.minutes = 20;
    host.set_rules(edited.clone()).expect("valid");
    account.set_trading_lock(host.clone());
    assert_eq!(minutes(&account), 20, "at once on a quiet day");
    // An agent's loosening waits for the next live day, so it does here.
    let mut loose = edited.clone();
    loose.pause.minutes = 1;
    host.set_rules_by(loose.clone(), Actor::Agent)
        .expect("valid");
    account.set_trading_lock(host.clone());
    assert_eq!(minutes(&account), 20);
    // After a close the trader's own edit waits for a jump back.
    lose(&mut account, OPEN + MINUTE, 10);
    host.set_rules(loose).expect("valid");
    account.set_trading_lock(host.clone());
    assert_eq!(minutes(&account), 20);
    account.reset_timeline();
    account.seed(&print(OPEN, 1000));
    assert_eq!(minutes(&account), 1);
}

/// Leaving a recording gives the chart back to the live day at once, and the
/// next recording starts on a day of its own.
#[test]
fn the_source_says_which_day_a_chart_is_on() {
    let dir = ScratchDir::new("replay-source");
    let host = host(pausing());
    let mut account = chart(&dir, &host, SessionSource::Live);
    account.on_trade(&print(LIVE, 1000));
    assert!(!day(&account).0.replay);
    account.set_session_source(SessionSource::Replay);
    lose(&mut account, OPEN, 10);
    lose(&mut account, OPEN + MINUTE, 10);
    assert!(!buy(&mut account), "paused");
    account.set_session_source(SessionSource::Replay);
    account.on_trade(&print(OPEN + 2 * MINUTE, 1000));
    assert!(buy(&mut account), "another recording");
    account.on_trade(&print(OPEN + 2 * MINUTE + 1, 1000));
    account.flatten();
    account.set_session_source(SessionSource::Live);
    let (report, result, _) = day(&account);
    assert!(!report.replay);
    assert_eq!(result, "0");
    assert!(buy(&mut account), "the live day never paused");
}

/// What a watched script is asked with is the recording's clock and closes.
#[test]
fn a_question_carries_the_recordings_time_and_closes() {
    let dir = ScratchDir::new("replay-question");
    let host = host(LockRules::default());
    let mut account = chart(&dir, &host, SessionSource::Replay);
    account.record_lock_questions(true);
    lose(&mut account, OPEN, 10);
    let _ = account.take_lock_questions();
    account.on_trade(&print(OPEN + 5 * MINUTE, 1000));
    assert!(buy(&mut account));
    let question = account.take_lock_questions().0.remove(0);
    assert_eq!(question.told_ms, Ok(OPEN + 5 * MINUTE));
    assert_eq!(question.told_time, Ok(ClockTime::hm(9, 5)));
    let asked = question.day.expect("told");
    assert_eq!(asked.session_date, "2025-12-03");
    let closes = asked.closes.expect("whole");
    let stood: Vec<_> = (closes.iter()).map(|one| (one.at_ms, one.points)).collect();
    assert_eq!(stood, [(OPEN + 2_000, Decimal::from(-10))]);
}

/// The live lock's files as another run left them, then `harm`ed.
fn opened(dir: &ScratchDir, harm: impl Fn(&std::path::Path)) -> store::HostedLock {
    let files = || {
        let rules = dir.path().join(store::RULES_FILE);
        store::HostedLock::open(rules, dir.path().join(store::DAY_FILE))
    };
    store::save_rules(&dir.path().join(store::RULES_FILE), &pausing()).expect("saved");
    let before = files();
    tell(&before.handle, LIVE);
    before.save();
    harm(dir.path());
    let hosted = files();
    tell(&hosted.handle, LIVE + MINUTE);
    if hosted.day_to_read().is_some() {
        tell(&hosted.handle, LIVE + 2 * MINUTE);
        hosted.join_day(hosted.day_to_read().expect("due").read());
    }
    hosted
}

/// A recording goes by the live rules: while nobody can read them, no entry goes
/// there either, before its first print included. The live day is no part of it.
#[test]
fn a_recording_waits_for_the_live_rules_and_never_for_the_live_day() {
    let damage = |dir: &std::path::Path, names: &[&str]| {
        for name in names {
            std::fs::write(dir.join(name), "day = \"half").expect("damaged");
        }
    };
    let another = "version = 1\nlock = \"another\"\nrules = false\n";
    type Harm<'a> = &'a dyn Fn(&std::path::Path);
    let rows: [(&str, Harm<'_>, bool, bool); 5] = [
        ("nothing", &|_| {}, true, true),
        (
            "rules",
            &|dir| damage(dir, &[store::RULES_FILE]),
            false,
            false,
        ),
        (
            "rules and copy",
            &|dir| damage(dir, &[store::RULES_FILE, store::LAST_GOOD_FILE]),
            false,
            false,
        ),
        (
            "day files",
            &|dir| damage(dir, &[store::DAY_FILE, store::RECORD_FILE]),
            false,
            true,
        ),
        (
            "a lock not in this build",
            &|dir| std::fs::write(dir.join(store::REQUIRED_FILE), another).expect("written"),
            false,
            false,
        ),
    ];
    for (row, harm, live, recording) in rows {
        for played in [false, true] {
            let dir = ScratchDir::new("replay-required");
            let hosted = opened(&dir, harm);
            let mut on_live = chart(&dir, &hosted.handle, SessionSource::Live);
            on_live.on_trade(&print(LIVE, 1000));
            assert_eq!(buy(&mut on_live), live, "{row}: live");
            let mut account = chart(&dir, &hosted.handle, SessionSource::Replay);
            if played {
                account.on_trade(&print(OPEN, 1000));
            } else {
                account.seed(&print(LIVE, 1000));
            }
            assert_eq!(buy(&mut account), recording, "{row} {played}");
            let report = account.trading_lock().expect("one is set").report();
            assert!(report.replay, "{row}");
            assert_eq!(report.routes[0].locked, !recording, "{row} {played}");

            // The trader's rules bring it back, on the recording's own day.
            (hosted.handle).set_rules(pausing()).expect("valid");
            account.set_trading_lock(hosted.handle.clone());
            assert!(buy(&mut account), "{row} {played}: saved again");
            let rules = account.trading_lock().expect("one").report().rules;
            assert_eq!(rules, pausing(), "{row} {played}");
        }
    }
}

/// 00:00 at -03:00 on 2025-12-04.
const MIDNIGHT: i64 = OPEN + 900 * MINUTE;

/// One losing close pauses entries for 15 minutes.
fn pausing_at_once() -> LockRules {
    let mut rules = pausing();
    rules.pause.after_losses = 1;
    rules
}

#[test]
fn a_recorded_day_stays_one_day_across_local_midnight() {
    let dated = |at| Some(CivilDate::from_ms(at, HOME));
    let rows = [
        ("named", dated(MIDNIGHT), MIDNIGHT - MINUTE, "2025-12-04"),
        ("unnamed", None, MIDNIGHT - MINUTE, "2025-12-03"),
        ("within one date", dated(OPEN), OPEN, "2025-12-03"),
    ];
    for (name, named, from, date) in rows {
        let dir = ScratchDir::new("replay-midnight");
        let mut account = chart(&dir, &host(pausing_at_once()), SessionSource::Replay);
        account.set_recorded_day(Some((from, named)));
        // The day joined in front keeps its own local date.
        account.seed(&print(from - 1_440 * MINUTE, 1000));
        let yesterday = CivilDate::from_ms(from - 1_440 * MINUTE, HOME).iso();
        assert_eq!(day(&account).0.session_date, Some(yesterday), "{name}");
        lose(&mut account, from, 10);
        account.on_trade(&print(from + 2 * MINUTE, 990));
        assert!(!buy(&mut account), "{name}: the loss still counts");
        let (report, result, _) = day(&account);
        assert_eq!(report.session_date.as_deref(), Some(date), "{name}");
        assert_eq!(result, "-10", "{name}");
    }
}

#[test]
fn a_live_day_still_resets_at_local_midnight() {
    let dir = ScratchDir::new("live-midnight");
    let host = host(pausing_at_once());
    // 23:59 on the live date.
    tell(&host, LIVE + 899 * MINUTE);
    let mut account = chart(&dir, &host, SessionSource::Live);
    lose(&mut account, OPEN, 10);
    assert!(!buy(&mut account), "paused");
    tell(&host, LIVE + 901 * MINUTE);
    assert!(buy(&mut account), "a new day");
}

/// 21:00 on 2025-12-03: where a UTC day starts in this zone.
const UTC_DAY: i64 = MIDNIGHT - 180 * MINUTE;

/// No entries from 17:55 on a losing day.
fn cutting() -> LockRules {
    let mut rules = LockRules::default();
    rules.cutoff.enabled = true;
    rules.cutoff.at = ClockTime::from_ms(OPEN + 535 * MINUTE, HOME);
    rules
}

/// A chart playing the UTC day of 2025-12-04.
fn utc_day(dir: &ScratchDir, rules: LockRules) -> PaperAccount {
    let mut account = chart(dir, &host(rules), SessionSource::Replay);
    let date = CivilDate::from_ms(MIDNIGHT, HOME);
    account.set_recorded_day(Some((UTC_DAY, Some(date))));
    account.on_trade(&print(UTC_DAY, 1000));
    account
}

fn shut(account: &PaperAccount) -> bool {
    let lock = account.lock_on(Route::Sim).expect("its own");
    lock.judge(SIM_WIN, None) != Answer::Pass
}

const SIM_WIN: RouteAsset<'static> = RouteAsset {
    route: Route::Sim,
    asset: "WIN",
};

#[test]
fn an_evening_cutoff_ends_at_local_midnight_and_trips_again_at_its_hour() {
    let (at_22, at_10, at_18) = (
        UTC_DAY + 60 * MINUTE,
        MIDNIGHT + 600 * MINUTE,
        MIDNIGHT + 1_080 * MINUTE,
    );
    // Where a seek lands after 22:00, then each print told and whether it shuts.
    type Row<'a> = (&'a str, Option<i64>, &'a [(i64, bool)]);
    let rows: [Row<'_>; 3] = [
        ("played", None, &[(at_10, false), (at_18, true)]),
        (
            "sought over midnight",
            Some(at_10 - MINUTE),
            &[(at_10, false), (at_18, true)],
        ),
        (
            "sought back to the start",
            Some(UTC_DAY),
            &[(at_22, false), (at_18, false)],
        ),
    ];
    for (name, seek, prints) in rows {
        let dir = ScratchDir::new("replay-cutoff");
        let mut account = utc_day(&dir, cutting());
        lose(&mut account, UTC_DAY + 30 * MINUTE, 10);
        account.on_trade(&print(at_22, 990));
        assert!(shut(&account), "{name}: the evening");
        if let Some(landed) = seek {
            account.reset_timeline();
            account.seed(&print(landed, 990));
        }
        for (at, expected) in prints {
            account.on_trade(&print(*at, 990));
            assert_eq!(shut(&account), *expected, "{name}: {at}");
        }
    }
}

#[test]
fn every_other_lock_of_a_recorded_day_stays_over_local_midnight() {
    type Set = fn(&LockHandle);
    let rows: [(&str, Set); 4] = [
        ("daily limit", |lock| {
            lock.record_unattributed(SIM_WIN, Decimal::from(-10));
        }),
        ("running pause", |lock| {
            lock.pause_now(SIM_WIN, 240).expect("paused");
        }),
        ("kill switch", |lock| lock.trip_day().expect("tripped")),
        ("hand lock", |lock| lock.lock_now(SIM_WIN).expect("locked")),
    ];
    for (name, set) in rows {
        let dir = ScratchDir::new("replay-stays");
        let mut rules = cutting();
        rules.daily_loss.enabled = name == "daily limit";
        rules.daily_loss.limit_points = Decimal::from(5);
        let mut account = utc_day(&dir, rules);
        account.on_trade(&print(UTC_DAY + 60 * MINUTE, 1000));
        set(account.lock_on(Route::Sim).expect("its own"));
        assert!(shut(&account), "{name}: set");
        account.on_trade(&print(MIDNIGHT + 30 * MINUTE, 1000));
        assert!(shut(&account), "{name}: after midnight");
    }
}
