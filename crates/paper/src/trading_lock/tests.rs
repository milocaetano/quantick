//! The lock's owner tests, on a day shaped like the trader's 2026-12-03
//! REAL session: each rule alone, each loss basis, the whole profile in
//! both modes, a mid-day rule change, partial exits and a restart.

use quantick_engine::Side;
use quantick_trading::{ClosedTrade, ExitReason};

use super::*;
use crate::scratch::ScratchDir;

#[path = "mark_tests.rs"]
mod mark_tests;

const MINUTE: i64 = 60_000;
/// 09:00 at -03:00 on 2026-12-03.
const OPEN_MS: i64 = 1_764_763_200_000;

fn today() -> CivilDate {
    CivilDate::from_ymd(2026, 12, 3)
}

fn tomorrow() -> CivilDate {
    today().offset_days(1)
}

/// One position of the day: entered `at` minutes after the open with `lots`
/// contracts and a stop `stop` points away, closed five minutes later for
/// `pnl` points times contracts.
#[derive(Clone, Copy)]
struct Position {
    at: i64,
    lots: i64,
    stop: Option<i64>,
    pnl: i64,
}

const fn position(at: i64, lots: i64, stop: i64, pnl: i64) -> Position {
    Position {
        at,
        lots,
        stop: Some(stop),
        pnl,
    }
}

/// The trader's day: +296 (3), -140 (1), -135 (1), +90 (2), -1455 (3, 485
/// a contract against a 490 stop), -690 (3), -360 (3), +1206 (4).
const REAL_DAY: [Position; 8] = [
    position(0, 3, 150, 296),
    position(12, 1, 140, -140),
    position(20, 1, 135, -135),
    position(26, 2, 100, 90),
    position(40, 3, 490, -1455),
    position(60, 3, 250, -690),
    position(72, 3, 130, -360),
    position(90, 4, 400, 1206),
];

/// The trader's own values, every rule on.
fn profile() -> LockRules {
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    rules.daily_loss.enabled = true;
    rules.pause.enabled = true;
    rules.stop.enabled = true;
    rules
}

/// The shipped values with one rule on.
fn only(rule: LockRule) -> LockRules {
    let mut rules = LockRules::default();
    match rule {
        LockRule::MaxSize => rules.max_size.enabled = true,
        LockRule::DailyLoss => rules.daily_loss.enabled = true,
        LockRule::Pause => rules.pause.enabled = true,
        LockRule::Stop => rules.stop.enabled = true,
    }
    rules
}

fn loss_on(basis: LossBasis, limit: i64) -> LockRules {
    let mut rules = only(LockRule::DailyLoss);
    rules.daily_loss.basis = basis;
    rules.daily_loss.limit_points = Decimal::from(limit);
    rules
}

fn at(minutes: i64) -> i64 {
    OPEN_MS + minutes * MINUTE
}

fn closed(opened_ms: i64, lots: i64, pnl: i64) -> ClosedTrade {
    ClosedTrade {
        side: Side::Buy,
        quantity: Decimal::from(lots),
        entry_price: Decimal::from(100),
        exit_price: Decimal::from(100),
        opened_ms,
        closed_ms: opened_ms + 5 * MINUTE,
        pnl_points: Decimal::from(pnl),
        exit_reason: ExitReason::Manual,
        entry_agg_id: None,
        exit_agg_id: None,
        mae_points: None,
        mfe_points: None,
        fees_points: Decimal::ZERO,
    }
}

fn entry(position: &Position) -> Entry {
    Entry {
        exposure: Decimal::from(position.lots),
        stop_points: position.stop.map(Decimal::from),
    }
}

/// A verdict without its sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Pass,
    Warn(LockRule),
    Refuse(LockRule),
}

use LockRule::{DailyLoss, MaxSize, Pause, Stop};
use Seen::{Pass, Refuse, Warn};

fn seen(verdict: &Verdict) -> Seen {
    match verdict {
        Verdict::Pass => Pass,
        Verdict::Warn(refusal) => Warn(refusal.rule),
        Verdict::Refuse(refusal) => Refuse(refusal.rule),
    }
}

/// A lock that started today under `rules`.
fn lock_on(rules: LockRules) -> TradingLock {
    let mut lock = TradingLock::new(rules, None);
    lock.tell(OPEN_MS, today());
    lock
}

/// Walk `day` on SIM: each entry is judged at its minute, and one the lock
/// lets go closes five minutes later; a refused one never trades.
fn walk(lock: &mut TradingLock, day: &[Position]) -> Vec<Verdict> {
    day.iter()
        .map(|position| {
            lock.tell(at(position.at), today());
            let verdict = lock.judge(Route::Sim, Some(&entry(position)));
            if !matches!(verdict, Verdict::Refuse(_)) {
                lock.tell(at(position.at + 5), today());
                let trade = closed(at(position.at), position.lots, position.pnl);
                lock.record_close(Route::Sim, &trade);
            }
            verdict
        })
        .collect()
}

#[test]
fn the_real_day_is_refused_at_the_right_entries_rule_by_rule() {
    let cases: [(&str, LockRules, [Seen; 8]); 8] = [
        (
            "size alone: every position over 2 contracts",
            only(MaxSize),
            [
                Refuse(MaxSize),
                Pass,
                Pass,
                Pass,
                Refuse(MaxSize),
                Refuse(MaxSize),
                Refuse(MaxSize),
                Refuse(MaxSize),
            ],
        ),
        (
            "pause alone: 10 min after each pair of losses",
            only(Pause),
            [
                Pass,
                Pass,
                Pass,
                Refuse(Pause),
                Pass,
                Pass,
                Refuse(Pause),
                Pass,
            ],
        ),
        (
            "stop alone: every stop sat within 500 a contract",
            only(Stop),
            [Pass; 8],
        ),
        (
            "net loss: -1344 after the -1455",
            loss_on(LossBasis::Net, 1200),
            [
                Pass,
                Pass,
                Pass,
                Pass,
                Pass,
                Refuse(DailyLoss),
                Refuse(DailyLoss),
                Refuse(DailyLoss),
            ],
        ),
        (
            "gross loss: 1730 of losing closes after the -1455",
            loss_on(LossBasis::Gross, 1200),
            [
                Pass,
                Pass,
                Pass,
                Pass,
                Pass,
                Refuse(DailyLoss),
                Refuse(DailyLoss),
                Refuse(DailyLoss),
            ],
        ),
        (
            "peak loss: 1640 below the +296 best after the -1455",
            loss_on(LossBasis::Peak, 1200),
            [
                Pass,
                Pass,
                Pass,
                Pass,
                Pass,
                Refuse(DailyLoss),
                Refuse(DailyLoss),
                Refuse(DailyLoss),
            ],
        ),
        (
            "the whole profile refuses: size first, then the pause",
            profile(),
            [
                Refuse(MaxSize),
                Pass,
                Pass,
                Refuse(Pause),
                Refuse(MaxSize),
                Refuse(MaxSize),
                Refuse(MaxSize),
                Refuse(MaxSize),
            ],
        ),
        (
            "the whole profile warns: every position trades, each breach said",
            LockRules {
                mode: LockMode::Warn,
                ..profile()
            },
            [
                Warn(MaxSize),
                Pass,
                Pass,
                Warn(Pause),
                Warn(MaxSize),
                Warn(DailyLoss),
                Warn(DailyLoss),
                Warn(DailyLoss),
            ],
        ),
    ];
    for (name, rules, expected) in cases {
        let mut lock = lock_on(rules);
        let verdicts = walk(&mut lock, &REAL_DAY);
        let got: Vec<Seen> = verdicts.iter().map(seen).collect();
        assert_eq!(got, expected, "{name}");
    }
}

#[test]
fn each_loss_basis_counts_its_own_loss() {
    // Closes in points times contracts against a limit of 500; the index of
    // the close after which entries lock, by net, gross and peak.
    let cases: [(&[i64], [Option<usize>; 3]); 3] = [
        (&[500, -300, 400, -300], [None, Some(3), None]),
        (&[-300, 400, -300], [None, Some(2), None]),
        (&[800, -900], [None, Some(1), Some(1)]),
    ];
    let bases = [LossBasis::Net, LossBasis::Gross, LossBasis::Peak];
    for (closes, expected) in cases {
        for (basis, expected) in bases.into_iter().zip(expected) {
            let mut lock = lock_on(loss_on(basis, 500));
            let mut locked_after = None;
            for (index, pnl) in (0_i64..).zip(closes) {
                lock.tell(at(index * 10), today());
                lock.record_close(Route::Sim, &closed(at(index * 10), 1, *pnl));
                let locked = matches!(lock.judge(Route::Sim, None), Verdict::Refuse(_));
                if locked && locked_after.is_none() {
                    locked_after = usize::try_from(index).ok();
                }
            }
            assert_eq!(locked_after, expected, "{basis:?} over {closes:?}");
        }
    }
}

#[test]
fn every_refusal_names_its_rule_and_number() {
    let mut day = lock_on(loss_on(LossBasis::Net, 1200));
    walk(&mut day, &REAL_DAY[..5]);
    let mut paused = lock_on(only(Pause));
    walk(&mut paused, &REAL_DAY[..3]);
    paused.tell(at(26), today());
    let mut exact = lock_on(loss_on(LossBasis::Net, 1200));
    exact.record_close(Route::Sim, &closed(at(0), 2, -1200));
    let (mut ending, mut ended) = (lock_on(only(Pause)), lock_on(only(Pause)));
    walk(&mut ending, &REAL_DAY[..3]);
    walk(&mut ended, &REAL_DAY[..3]);
    ending.tell(at(35) - 1, today());
    ended.tell(at(35), today());
    let sized = lock_on(profile());
    let cases: [(&str, &TradingLock, Option<Entry>, Option<&str>); 10] = [
        (
            "the daily limit",
            &day,
            None,
            Some(
                "day loss -1344 passed your limit of -1200 pts - no entries until the next session",
            ),
        ),
        (
            "the pause, nine minutes in",
            &paused,
            None,
            Some("2 losing closes in a row: entries pause 10 min, 9m 00s left"),
        ),
        (
            "the limit reached exactly",
            &exact,
            None,
            Some(
                "day loss -1200 reached your limit of -1200 pts - no entries until the next session",
            ),
        ),
        (
            "a millisecond before the pause ends",
            &ending,
            None,
            Some("2 losing closes in a row: entries pause 10 min, 0m 01s left"),
        ),
        ("ten minutes after the second loss", &ended, None, None),
        (
            "3 contracts",
            &sized,
            Some(Entry {
                exposure: Decimal::from(3),
                stop_points: Some(Decimal::from(100)),
            }),
            Some("this order leaves 3 contracts open - over your limit of 2"),
        ),
        (
            "2 contracts at a 500 stop is the edge, inside",
            &sized,
            Some(Entry {
                exposure: Decimal::TWO,
                stop_points: Some(Decimal::from(500)),
            }),
            None,
        ),
        (
            "a stop 510 away",
            &sized,
            Some(Entry {
                exposure: Decimal::ONE,
                stop_points: Some(Decimal::from(510)),
            }),
            Some("this entry's stop is 510 pts away per contract - over your limit of 500 pts"),
        ),
        (
            "no stop",
            &sized,
            Some(Entry {
                exposure: Decimal::ONE,
                stop_points: None,
            }),
            Some("this entry carries no stop - every entry needs one within 500 pts per contract"),
        ),
        ("no day rule stands against any entry", &sized, None, None),
    ];
    for (name, lock, entry, expected) in cases {
        let sentence = match lock.judge(Route::Sim, entry.as_ref()) {
            Verdict::Refuse(refusal) => Some(refusal.sentence),
            other => {
                assert_eq!(other, Verdict::Pass, "{name}");
                None
            }
        };
        assert_eq!(sentence.as_deref(), expected, "{name}");
    }
}

#[test]
fn partial_exits_of_one_position_are_one_losing_close() {
    let mut lock = lock_on(only(Pause));
    let opened = at(0);
    lock.record_close(Route::Sim, &closed(opened, 1, -50));
    lock.record_close(Route::Sim, &closed(opened, 1, -60));
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Pass,
        "one position, two partials"
    );
    lock.record_close(Route::Sim, &closed(at(10), 1, -70));
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Refuse(Pause),
        "the second losing position"
    );
    // A later partial of the position the pause answered starts nothing new.
    lock.tell(at(30), today());
    lock.record_close(Route::Sim, &closed(at(10), 1, -10));
    lock.record_close(Route::Sim, &closed(at(20), 1, -10));
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Pass,
        "one loss since the pause"
    );
    // A position that took profit on one part and was stopped on the rest
    // is a losing position.
    lock.tell(at(60), today());
    lock.record_close(Route::Sim, &closed(at(40), 1, 50));
    lock.record_close(Route::Sim, &closed(at(40), 1, -200));
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Refuse(Pause),
        "+50 then -200 extends the run to two"
    );
}

#[test]
fn each_route_keeps_its_own_day() {
    let mut lock = lock_on(loss_on(LossBasis::Net, 1200));
    lock.record_close(Route::Real, &closed(at(0), 3, -1455));
    assert_eq!(seen(&lock.judge(Route::Real, None)), Refuse(DailyLoss));
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Pass,
        "SIM lost nothing"
    );
    let report = lock.report();
    let real = &report.routes[2];
    assert_eq!(
        (
            real.route.as_str(),
            real.result_points.as_str(),
            real.budget_left_points.as_deref()
        ),
        ("real", "-1455", Some("0")),
    );
    assert!(real.locked && real.size_allowed_now.as_deref() == Some("0"));
    let sim = &report.routes[0];
    assert_eq!(
        (
            sim.route.as_str(),
            sim.locked,
            sim.budget_left_points.as_deref()
        ),
        ("sim", false, Some("1200"))
    );
    assert_eq!(report.session_date.as_deref(), Some("2026-12-03"));
}

#[test]
fn a_rule_change_waits_for_the_next_session_date() {
    // Tightening mid-day: the day began with every rule off.
    let mut loose = lock_on(LockRules::default());
    let day = loose.take_changed().expect("a fresh day is saved");
    let mut tightened = TradingLock::new(profile(), Some(day));
    tightened.tell(at(30), today());
    let three = Entry {
        exposure: Decimal::from(3),
        stop_points: None,
    };
    assert_eq!(
        seen(&tightened.judge(Route::Sim, Some(&three))),
        Pass,
        "today keeps its rules"
    );
    assert_eq!(tightened.report().next_rules, Some(profile()));
    tightened.tell(at(30), tomorrow());
    assert_eq!(
        seen(&tightened.judge(Route::Sim, Some(&three))),
        Refuse(MaxSize),
        "tomorrow"
    );

    // Loosening mid-day never unlocks today.
    let mut strict = lock_on(loss_on(LossBasis::Net, 1200));
    walk(&mut strict, &REAL_DAY[..5]);
    let day = strict.take_changed().expect("the day moved");
    let mut loosened = TradingLock::new(LockRules::default(), Some(day));
    loosened.tell(at(50), today());
    assert_eq!(
        seen(&loosened.judge(Route::Sim, None)),
        Refuse(DailyLoss),
        "still today"
    );
    loosened.tell(at(50), tomorrow());
    assert_eq!(
        seen(&loosened.judge(Route::Sim, None)),
        Pass,
        "the next session"
    );
    assert_eq!(loosened.report().next_rules, None);
}

#[test]
fn a_restart_resumes_the_locked_day_from_its_own_file() {
    let dir = ScratchDir::new("trading-lock-restart");
    let rules_path = dir.path().join(store::RULES_FILE);
    let day_path = dir.path().join(store::DAY_FILE);
    let text = toml::to_string(&loss_on(LossBasis::Net, 1200)).expect("rules serialize");
    std::fs::write(&rules_path, text).expect("rules written");

    let mut before = TradingLock::new(store::load_rules(&rules_path), None);
    before.tell(OPEN_MS, today());
    walk(&mut before, &REAL_DAY[..5]);
    store::save_day(&day_path, &before.take_changed().expect("the day moved"));
    assert_eq!(before.take_changed(), None, "saved once per change");

    let mut after = TradingLock::new(store::load_rules(&rules_path), store::load_day(&day_path));
    after.tell(at(46), today());
    before.tell(at(46), today());
    assert_eq!(after.report(), before.report());
    assert_eq!(seen(&after.judge(Route::Sim, None)), Refuse(DailyLoss));
}

#[test]
fn unreadable_files_leave_every_rule_off_and_no_day() {
    let dir = ScratchDir::new("trading-lock-unreadable");
    let path = dir.path().join("broken.toml");
    std::fs::write(&path, "max_size = \"two\"\nunknown = 1\n").expect("written");
    assert_eq!(store::load_rules(&path), LockRules::default());
    assert_eq!(store::load_day(&path), None);
    assert_eq!(
        store::load_rules(&dir.path().join("missing.toml")),
        LockRules::default()
    );
}

#[path = "edit_tests.rs"]
mod edit_tests;
