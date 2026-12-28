//! The lock's owner tests, on a day shaped like the trader's 2026-12-03
//! REAL session: each rule alone, each loss basis, the whole profile in
//! both modes, a mid-day rule change, partial exits and a restart.

use quantick_engine::Side;
use quantick_trading::ClosedTrade;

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
        LockRule::Cutoff => rules.cutoff.enabled = true,
        // Both act under the daily loss limit.
        LockRule::StopBudget | LockRule::AutoFlatten => rules.daily_loss.enabled = true,
        // No switch: the trader's lock stands whatever is on.
        LockRule::Manual => {}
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
        pnl_points: Decimal::from(pnl),
        ..ClosedTrade::new(
            Side::Buy,
            Decimal::from(lots),
            Decimal::from(100),
            Decimal::from(100),
            opened_ms,
            opened_ms + 5 * MINUTE,
        )
    }
}

fn entry(position: &Position) -> Entry {
    flat_entry(position.lots, position.stop)
}

/// An entry of `lots` from flat, its stop `stop` points away.
fn flat_entry(lots: i64, stop: Option<i64>) -> Entry {
    Entry {
        quantity: Decimal::from(lots),
        reducing: Decimal::ZERO,
        held: Decimal::ZERO,
        exposure: Decimal::from(lots),
        stop_points: stop.map(Decimal::from),
    }
}

/// The REAL day's net after its -1455: a close that locks a 1200 limit.
fn lose_the_day(lock: &mut TradingLock) {
    lock.tell(at(45), today(), ClockTime::hm(9, 0));
    lock.record_close(Route::Sim, &closed(at(40), 3, -1344));
}

/// A verdict without its sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Pass,
    Trim(LockRule),
    Warn(LockRule),
    Refuse(LockRule),
}

use LockRule::{DailyLoss, MaxSize, Pause, Stop, StopBudget};
use Seen::{Pass, Refuse, Trim, Warn};

/// The lock's own rule that `rule` names.
fn named(rule: Rule) -> LockRule {
    let all = [
        MaxSize,
        DailyLoss,
        Pause,
        Stop,
        StopBudget,
        LockRule::AutoFlatten,
        LockRule::Cutoff,
        LockRule::Manual,
    ];
    (all.into_iter())
        .find(|own| (own.id(), own.name()) == (rule.id, rule.name))
        .expect("a rule of the lock's own")
}

fn seen(verdict: &Answer) -> Seen {
    match verdict {
        Answer::Pass => Pass,
        Answer::Trim { note, .. } => Trim(named(note.rule)),
        Answer::Warn(refusal) => Warn(named(refusal.rule)),
        Answer::Refuse(refusal) => Refuse(named(refusal.rule)),
    }
}

/// A lock that started today under `rules`.
fn lock_on(rules: LockRules) -> TradingLock {
    let mut lock = TradingLock::new(rules, None);
    lock.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    lock
}

/// Walk `day` on SIM: each entry is judged at its minute, and one the lock
/// lets go closes five minutes later — a trimmed one with its share of the
/// result; a refused one never trades.
fn walk(lock: &mut TradingLock, day: &[Position]) -> Vec<Answer> {
    day.iter()
        .map(|position| {
            lock.tell(at(position.at), today(), ClockTime::hm(9, 0));
            let verdict = lock.judge(Route::Sim, Some(&entry(position)));
            let lots = Decimal::from(position.lots);
            let traded = match &verdict {
                Answer::Refuse(_) => None,
                Answer::Trim { to, .. } => Some(*to),
                Answer::Pass | Answer::Warn(_) => Some(lots),
            };
            if let Some(traded) = traded {
                lock.tell(at(position.at + 5), today(), ClockTime::hm(9, 0));
                let mut trade = closed(at(position.at), position.lots, position.pnl);
                trade.quantity = traded;
                trade.pnl_points = trade.pnl_points * traded / lots;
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
            "size alone: every position over 2 contracts is trimmed to 2",
            only(MaxSize),
            [
                Trim(MaxSize),
                Pass,
                Pass,
                Pass,
                Trim(MaxSize),
                Trim(MaxSize),
                Trim(MaxSize),
                Trim(MaxSize),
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
            "net loss: the -1455's 3 x 490 stop is past the 1200 + 100 budget; \
             after the -690, 621 left sizes 2 and 381 left sizes 1",
            loss_on(LossBasis::Net, 1200),
            [
                Pass,
                Pass,
                Pass,
                Pass,
                Refuse(StopBudget),
                Pass,
                Trim(DailyLoss),
                Trim(DailyLoss),
            ],
        ),
        (
            "gross loss: 235 left after the -690 allows a last contract, and \
             its 400 stop is past the 115 + 100 then left",
            loss_on(LossBasis::Gross, 1200),
            [
                Pass,
                Pass,
                Pass,
                Pass,
                Refuse(StopBudget),
                Pass,
                Trim(DailyLoss),
                Refuse(StopBudget),
            ],
        ),
        (
            "peak loss: 325 left after the -690 sizes 1, then 205 left a last \
             contract whose 400 stop is past 305",
            loss_on(LossBasis::Peak, 1200),
            [
                Pass,
                Pass,
                Pass,
                Pass,
                Refuse(StopBudget),
                Pass,
                Trim(DailyLoss),
                Refuse(StopBudget),
            ],
        ),
        (
            "the whole profile trims to 2, pauses, and locks after the -970 of a \
             trimmed -1455 passes 1000",
            profile(),
            [
                Trim(MaxSize),
                Pass,
                Pass,
                Refuse(Pause),
                Trim(MaxSize),
                Refuse(DailyLoss),
                Refuse(DailyLoss),
                Refuse(DailyLoss),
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
                lock.tell(at(index * 10), today(), ClockTime::hm(9, 0));
                lock.record_close(Route::Sim, &closed(at(index * 10), 1, *pnl));
                let locked = matches!(lock.judge(Route::Sim, None), Answer::Refuse(_));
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
    lose_the_day(&mut day);
    let mut paused = lock_on(only(Pause));
    walk(&mut paused, &REAL_DAY[..3]);
    paused.tell(at(26), today(), ClockTime::hm(9, 0));
    let mut exact = lock_on(loss_on(LossBasis::Net, 1200));
    exact.record_close(Route::Sim, &closed(at(0), 2, -1200));
    let (mut ending, mut ended) = (lock_on(only(Pause)), lock_on(only(Pause)));
    walk(&mut ending, &REAL_DAY[..3]);
    walk(&mut ended, &REAL_DAY[..3]);
    ending.tell(at(35) - 1, today(), ClockTime::hm(9, 0));
    ended.tell(at(35), today(), ClockTime::hm(9, 0));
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
            Some(flat_entry(3, Some(100))),
            Some("trimmed to 2 by the lock - your max size is 2"),
        ),
        (
            "2 contracts at a 500 stop is the edge, inside",
            &sized,
            Some(flat_entry(2, Some(500))),
            None,
        ),
        (
            "a stop 510 away",
            &sized,
            Some(flat_entry(1, Some(510))),
            Some("this entry's stop is 510 pts away per contract - over your limit of 500 pts"),
        ),
        (
            "no stop",
            &sized,
            Some(flat_entry(1, None)),
            Some("this entry carries no stop - every entry needs one within 500 pts per contract"),
        ),
        ("no day rule stands against any entry", &sized, None, None),
    ];
    for (name, lock, entry, expected) in cases {
        let sentence = match lock.judge(Route::Sim, entry.as_ref()) {
            Answer::Refuse(refusal) | Answer::Trim { note: refusal, .. } => Some(refusal.sentence),
            other => {
                assert_eq!(other, Answer::Pass, "{name}");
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
    lock.tell(at(30), today(), ClockTime::hm(9, 0));
    lock.record_close(Route::Sim, &closed(at(10), 1, -10));
    lock.record_close(Route::Sim, &closed(at(20), 1, -10));
    assert_eq!(
        seen(&lock.judge(Route::Sim, None)),
        Pass,
        "one loss since the pause"
    );
    // A position that took profit on one part and was stopped on the rest
    // is a losing position.
    lock.tell(at(60), today(), ClockTime::hm(9, 0));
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
fn a_loosening_restart_never_unlocks_today() {
    let mut strict = lock_on(loss_on(LossBasis::Net, 1200));
    lose_the_day(&mut strict);
    let day = strict.take_changed().expect("the day moved");
    let mut loosened = TradingLock::new(LockRules::default(), Some(day));
    loosened.tell(at(50), today(), ClockTime::hm(9, 0));
    assert_eq!(
        seen(&loosened.judge(Route::Sim, None)),
        Refuse(DailyLoss),
        "still today"
    );
    loosened.tell(at(50), tomorrow(), ClockTime::hm(9, 0));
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
    before.tell(OPEN_MS, today(), ClockTime::hm(9, 0));
    lose_the_day(&mut before);
    store::save_day(&day_path, &before.take_changed().expect("the day moved")).expect("saved");
    assert_eq!(before.take_changed(), None, "saved once per change");

    let mut after = TradingLock::new(
        store::load_rules(&rules_path),
        store::read_day(&day_path).expect("reads"),
    );
    after.tell(at(46), today(), ClockTime::hm(9, 0));
    before.tell(at(46), today(), ClockTime::hm(9, 0));
    assert_eq!(after.report(), before.report());
    assert_eq!(seen(&after.judge(Route::Sim, None)), Refuse(DailyLoss));
}

#[test]
fn unreadable_files_leave_every_rule_off_and_no_day() {
    let dir = ScratchDir::new("trading-lock-unreadable");
    let path = dir.path().join("broken.toml");
    std::fs::write(&path, "max_size = \"two\"\nunknown = 1\n").expect("written");
    assert_eq!(store::load_rules(&path), LockRules::default());
    assert!(matches!(
        store::read_day(&path),
        Err(PaperError::Unreadable(_))
    ));
    assert_eq!(
        store::load_rules(&dir.path().join("missing.toml")),
        LockRules::default()
    );
}

#[path = "edit_tests.rs"]
mod edit_tests;

#[path = "rules_file_tests.rs"]
mod rules_file_tests;

#[path = "record_tests.rs"]
mod record_tests;

#[path = "budget_tests.rs"]
mod budget_tests;

#[path = "cutoff_tests.rs"]
mod cutoff_tests;

#[path = "asset_tests.rs"]
mod asset_tests;

/// What ends a losing run: a position at or above zero before fees, and a new
/// session date. The same date told again keeps the run.
#[test]
fn a_losing_run_is_read_before_fees_and_ends_with_the_session_date() {
    let streak = |lock: &TradingLock| {
        let day = lock.day.as_ref().expect("a day runs");
        day.kept
            .ledger(Route::Sim.into())
            .map_or(0, |ledger| ledger.losing_streak)
    };
    let mut rules = only(LockRule::Pause);
    rules.pause.after_losses = 5;
    let mut lock = lock_on(rules);
    let close = |lock: &mut TradingLock, minutes: i64, pnl: i64, fees: i64| {
        let mut trade = closed(at(minutes), 1, pnl);
        trade.fees_points = Decimal::from(fees);
        lock.record_close(Route::Sim, &trade);
        streak(lock)
    };
    assert_eq!(close(&mut lock, 0, -50, 0), 1);
    assert_eq!(close(&mut lock, 10, -50, 0), 2);
    assert_eq!(close(&mut lock, 20, 0, 0), 0, "breakeven ends the run");
    assert_eq!(close(&mut lock, 30, -50, 0), 1);
    assert_eq!(
        close(&mut lock, 40, 5, 20),
        0,
        "a win the fees ate still ends the run"
    );
    assert_eq!(close(&mut lock, 50, -50, 0), 1);
    lock.tell(at(60), today(), ClockTime::hm(23, 59));
    assert_eq!(streak(&lock), 1, "the same date keeps the run");
    lock.tell(at(70), tomorrow(), ClockTime::hm(0, 0));
    assert_eq!(streak(&lock), 0, "a new date starts over");
    assert_eq!(close(&mut lock, 80, -50, 0), 1);
}
