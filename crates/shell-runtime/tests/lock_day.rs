//! The day as a lock script is told it, beside the trading lock that judges the
//! same day: a script written over `ask.day.closes` refuses exactly where the
//! native cutoff stands, on days told one by one and on random ones, through
//! partial exits, a clock set back, another time zone, midnight and restarts.

#![allow(clippy::expect_used, clippy::panic)]

use quantick_engine::civil::{CivilDate, TzOffset};
use quantick_engine::{Side, Trade};
use quantick_indicators::InputValue;
use quantick_indicators::javascript::{LockAnswer, LockAsk, LockScript};
use quantick_paper::PaperAccount;
use quantick_paper::kept_day::RouteAsset;
use quantick_paper::route::Route;
use quantick_paper::trading_lock::store::{DAY_FILE, HostedLock, RULES_FILE, save_rules};
use quantick_paper::trading_lock::{Answer, ClockTime, LockMode, LockRule, LockRules};
use quantick_session::lock_watch::facts;
use quantick_shell_runtime::scripts::lock_script_runtime;
use quantick_trading::{Bracket, ClosedTrade, OrderIntent};
use rust_decimal::Decimal;

quantick_test_support::scratch!();

/// The native cutoff as a script: its time, then its two conditions.
const CUTOFF: &str = r#"
lock("Cutoff", {}, (ask) => {
  if (ask.day.unknown) return { refuse: "the day is not known: " + ask.day.unknown };
  const closes = ask.day.closes;
  if (closes.unknown) return { refuse: "the closes are not known: " + closes.unknown };
  const held = closes.some((close) => close.until >= from &&
    ((whenDown && Number(close.dayResult) < 0) || (whenLastLost && Number(close.positionResult) < 0)));
  if (held) return { refuse: "no entries from " + from };
});
const from = input.string("From", "12:00");
const whenDown = input.bool("While the day is down", true);
const whenLastLost = input.bool("While the last position lost", true);
"#;

const MINUTE: i64 = 60_000;
/// 09:00 at -03:00 on 2026-12-03.
const OPEN_MS: i64 = 1_764_763_200_000;
const HOME: TzOffset = TzOffset::new(-180);
const NOON: ClockTime = ClockTime::hm(12, 0);
const SIM: RouteAsset<'static> = RouteAsset {
    route: Route::Sim,
    asset: "WIN",
};

/// What happens on a day, one after the other.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// The machine's clock moves on, or is set back, by this many minutes.
    Minutes(i64),
    /// Another time zone, in minutes east of UTC.
    Zone(i32),
    /// A close of the position opened under this number.
    Close(i64, Decimal),
    /// Points no round trip carries.
    Points(Decimal),
    /// The app closes and opens again.
    Restart,
}
use Step::{Close, Minutes, Points, Restart, Zone};

/// One simulator account and the lock it answers to, which has no cutoff: the
/// script is told what a day kept without one holds. `native` is the same day
/// under the cutoff.
struct Desk {
    dir: ScratchDir,
    hosted: HostedLock,
    native: HostedLock,
    account: PaperAccount,
    script: LockScript,
    now_ms: i64,
    tz: TzOffset,
}

impl Desk {
    fn open(name: &str, (at, when_down, when_last_lost): (ClockTime, bool, bool)) -> Self {
        let dir = ScratchDir::new(name);
        let mut rules = LockRules {
            mode: LockMode::Warn,
            ..LockRules::default()
        };
        rules.cutoff.enabled = true;
        rules.cutoff.at = at;
        rules.cutoff.when_day_negative = when_down;
        rules.cutoff.when_last_trade_lost = when_last_lost;
        std::fs::create_dir(dir.join("native")).expect("a folder of its own");
        save_rules(&dir.join("native").join(RULES_FILE), &rules).expect("the rules are saved");
        rules.cutoff.enabled = false;
        save_rules(&dir.join(RULES_FILE), &rules).expect("the rules are saved");
        let [hosted, native] = Self::locks(&dir);
        let mut account = PaperAccount::with_trades_dir(dir.join("paper"));
        account.set_symbol("WINZ26");
        account.seed(&Trade {
            agg_id: 0,
            timestamp_ms: 0,
            price: Decimal::ONE_HUNDRED,
            quantity: Decimal::ONE,
            side: Side::Buy,
        });
        account.record_lock_questions(true);
        let mut script = LockScript::load(lock_script_runtime(), CUTOFF).expect("it loads");
        script.set_inputs(&[
            InputValue::Str(at.to_string()),
            InputValue::Bool(when_down),
            InputValue::Bool(when_last_lost),
        ]);
        let mut desk = Self {
            dir,
            hosted,
            native,
            account,
            script,
            now_ms: OPEN_MS,
            tz: HOME,
        };
        desk.answer_to_the_lock();
        desk.tell();
        desk
    }

    fn locks(dir: &ScratchDir) -> [HostedLock; 2] {
        [dir.path().to_owned(), dir.join("native")]
            .map(|home| HostedLock::open(home.join(RULES_FILE), home.join(DAY_FILE)))
    }

    fn answer_to_the_lock(&mut self) {
        self.account.set_trading_lock(self.hosted.handle.clone());
        self.account.set_lock_asset("WIN");
    }

    /// As the host does every frame.
    fn tell(&self) {
        let date = CivilDate::from_ms(self.now_ms, self.tz);
        let time = ClockTime::from_ms(self.now_ms, self.tz);
        for lock in [&self.hosted, &self.native] {
            lock.handle.tell(self.now_ms, date, time);
        }
    }

    fn take(&mut self, step: Step) {
        match step {
            Minutes(minutes) => self.now_ms += minutes * MINUTE,
            Zone(minutes) => self.tz = TzOffset::new(minutes),
            Close(opened, points) => {
                let price = Decimal::ONE_HUNDRED;
                let (side, one) = (Side::Buy, Decimal::ONE);
                let trade = ClosedTrade {
                    pnl_points: points,
                    ..ClosedTrade::new(side, one, price, price, opened, self.now_ms)
                };
                for lock in [&self.hosted, &self.native] {
                    lock.handle.record_close(SIM, &trade);
                }
            }
            Points(points) => {
                for lock in [&self.hosted, &self.native] {
                    lock.handle.record_unattributed(SIM, points);
                }
            }
            Restart => {
                self.hosted.save_at_exit();
                self.native.save_at_exit();
                [self.hosted, self.native] = Self::locks(&self.dir);
                self.answer_to_the_lock();
            }
        }
        self.tell();
        self.hosted.save();
        self.native.save();
    }

    /// What a new order is asked with.
    fn asked(&mut self) -> LockAsk {
        let one = OrderIntent {
            bracket: Bracket::none(),
            ..OrderIntent::market(Side::Buy, Decimal::ONE)
        };
        self.account.try_place_intent(one).expect("it only warns");
        let mut asked = self.account.take_lock_questions().0;
        assert_eq!(asked.len(), 1);
        facts::ask(asked.remove(0), Some(Decimal::ONE))
    }

    /// Whether the native cutoff stands and whether the script refuses.
    fn both(&mut self, name: &str) -> (bool, bool) {
        let ask = self.asked();
        let day = ask.day.as_ref().expect("told");
        assert!(day.closes.is_ok(), "{name}: {:?}", day.closes);
        let native = match self.native.handle.judge(SIM, None) {
            Answer::Pass => false,
            Answer::Warn(refusal) => {
                assert_eq!(refusal.rule.id, LockRule::Cutoff.id(), "{name}");
                true
            }
            other => panic!("{name}: {other:?}"),
        };
        let script = match self.script.ask(&ask) {
            Ok(LockAnswer::Nothing) => false,
            Ok(LockAnswer::Refuse(..)) => true,
            other => panic!("{name}: {other:?}"),
        };
        (native, script)
    }
}

fn points(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

/// Every step's end is asked about; the last answer is the row's own.
#[test]
fn a_script_over_the_closes_answers_as_the_native_cutoff() {
    const BOTH: (ClockTime, bool, bool) = (NOON, true, true);
    const DAY: (ClockTime, bool, bool) = (NOON, true, false);
    const LAST: (ClockTime, bool, bool) = (NOON, false, true);
    let close = |opened, points: i64| Close(opened, Decimal::from(points));
    let recorded: Vec<Step> = [
        (5, 296),
        (12, -140),
        (8, -135),
        (6, 90),
        (14, -1455),
        (20, -690),
        (12, -360),
        (18, 1206),
        (100, 900),
    ]
    .iter()
    .zip(0..)
    .flat_map(|((minutes, points), opened)| [Minutes(*minutes), close(opened, *points)])
    .collect();
    let rows: [(&str, _, Vec<Step>, bool); 21] = [
        (
            "down at 12:10, the clock set back, a restart, up at 11:10",
            BOTH,
            vec![
                Minutes(60),
                close(0, -100),
                Minutes(130),
                Minutes(-60),
                Restart,
                close(1, 300),
            ],
            true,
        ),
        ("no close", BOTH, vec![Minutes(200)], false),
        (
            "down, 11:59",
            BOTH,
            vec![close(0, -100), Minutes(179)],
            false,
        ),
        (
            "down, 12:00",
            BOTH,
            vec![close(0, -100), Minutes(180)],
            true,
        ),
        (
            "up again before 12:00",
            BOTH,
            vec![close(0, -100), Minutes(179), close(1, 200), Minutes(1)],
            false,
        ),
        (
            "down at 12:00, up a minute later",
            BOTH,
            vec![close(0, -100), Minutes(180), Minutes(1), close(1, 200)],
            true,
        ),
        (
            "down only after 12:00, then up",
            DAY,
            vec![
                Minutes(200),
                close(0, 50),
                close(1, -60),
                Minutes(9),
                close(2, 500),
            ],
            true,
        ),
        (
            "up, but the last lost",
            BOTH,
            vec![close(0, 300), close(1, -100), Minutes(180)],
            true,
        ),
        (
            "up, but the last lost, the day alone",
            DAY,
            vec![close(0, 300), close(1, -100), Minutes(180)],
            false,
        ),
        (
            "down though the last won, the last alone",
            LAST,
            vec![close(0, -300), close(1, 100), Minutes(180)],
            false,
        ),
        (
            "two parts of one position, a gain together",
            LAST,
            vec![close(0, 200), close(0, -150), Minutes(180)],
            false,
        ),
        (
            "two parts of one position, a loss together",
            LAST,
            vec![close(0, 200), close(0, -250), Minutes(180)],
            true,
        ),
        (
            "points no position carries leave the last one as it was",
            LAST,
            vec![close(0, 200), Points(points("-900")), Minutes(180)],
            false,
        ),
        (
            "down by less than a number adds up to",
            DAY,
            vec![
                Close(0, points("0.3")),
                Close(1, points("-0.1")),
                Close(2, points("-0.2000000000000000000001")),
                Minutes(180),
            ],
            true,
        ),
        (
            "exactly zero",
            DAY,
            vec![
                Close(0, points("0.1")),
                Close(1, points("0.2")),
                Close(2, points("-0.3")),
                Minutes(180),
            ],
            false,
        ),
        (
            "down at 12:01, the clock set back, up at 11:31",
            BOTH,
            vec![
                close(0, -100),
                Minutes(181),
                Minutes(-31),
                close(1, 300),
                Minutes(60),
            ],
            true,
        ),
        (
            "up at 12:01, the clock set back, down and up before 12:00",
            BOTH,
            vec![
                close(0, 100),
                Minutes(181),
                Minutes(-31),
                close(1, -300),
                Minutes(5),
                close(2, 400),
                Minutes(60),
            ],
            false,
        ),
        (
            "down at 10:00, then a zone where it is 13:00",
            BOTH,
            vec![
                Minutes(60),
                close(0, -100),
                Zone(0),
                Zone(-180),
                close(1, 300),
            ],
            true,
        ),
        (
            "the next day starts with none",
            BOTH,
            vec![Minutes(300), close(0, -100), Minutes(600)],
            false,
        ),
        (
            "down, midnight, the clock set back before it",
            BOTH,
            vec![
                Minutes(900),
                close(0, -100),
                Minutes(-30),
                Minutes(1),
                Restart,
            ],
            true,
        ),
        ("a recorded day", DAY, recorded, true),
    ];
    for (name, rules, steps, stands) in rows {
        let mut desk = Desk::open("lock-day-rows", rules);
        let mut last = desk.both(name);
        for step in steps {
            desk.take(step);
            last = desk.both(name);
            assert_eq!(
                last.0, last.1,
                "{name}, {step:?}: the native one, the script"
            );
        }
        assert_eq!(last.1, stands, "{name}");
    }
}

#[test]
fn random_days_answer_as_the_native_cutoff() {
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut pick = |most: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        i64::try_from(seed >> 33).expect("31 bits") % most
    };
    let mut answers = [0_u32; 2];
    for round in 0..40 {
        let at = ClockTime::from_ms(pick(24 * 60) * MINUTE, TzOffset::new(0));
        let rules = (at, pick(4) != 0, pick(4) != 0);
        let mut desk = Desk::open("lock-day-random", rules);
        let mut opened = 0;
        for number in 0..40 {
            let step = match pick(16) {
                0..5 => Minutes(pick(90)),
                5 => Minutes(-pick(240)),
                6 => Zone(i32::try_from(pick(25) - 12).expect("small") * 60),
                7 => Restart,
                8 => Points(Decimal::new(pick(4_000) - 2_000, 2)),
                part => {
                    // Now and then another part of the same position.
                    opened += i64::from(part > 10);
                    Close(opened, Decimal::new(pick(4_000) - 1_900, 2))
                }
            };
            desk.take(step);
            let name = format!("round {round}, step {number}, {step:?}, {rules:?}");
            let (native, script) = desk.both(&name);
            assert_eq!(native, script, "{name}: the native one, the script");
            answers[usize::from(native)] += 1;
        }
    }
    assert!(answers.iter().all(|count| *count > 300), "{answers:?}");
}

/// A close on another route or asset is no part of the day an order is asked
/// with; the clock is the one the lock was told.
#[test]
fn the_day_asked_is_this_accounts_alone() {
    let mut desk = Desk::open("lock-day-alone", (NOON, true, true));
    let lost = |desk: &Desk, at: RouteAsset<'_>| {
        let (one, price) = (Decimal::ONE, Decimal::ONE_HUNDRED);
        let trade = ClosedTrade::new(Side::Buy, one, price, price - one, 1, 2);
        desk.hosted.handle.record_close(at, &trade);
    };
    for route in [Route::Demo, Route::Real] {
        lost(&desk, RouteAsset { route, ..SIM });
    }
    lost(
        &desk,
        RouteAsset {
            asset: "BTC",
            ..SIM
        },
    );
    desk.take(Minutes(61));
    let ask = desk.asked();
    assert_eq!(ask.clock.as_deref(), Ok("10:01"));
    let day = ask.day.expect("told");
    assert_eq!((day.result, day.closes), (Decimal::ZERO, Ok(Vec::new())));
}
