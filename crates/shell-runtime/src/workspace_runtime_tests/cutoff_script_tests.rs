//! The trading lock's cutoff written as a lock script, saved and switched on
//! through the named calls alone, beside the cutoff itself: two apps live the
//! same day of real simulator orders. Every order, exit and sentence, and what
//! the entry buttons show, is the same in both, but for:
//!
//! - the buttons, held up to a second later by the script;
//! - the lock's name before the script's sentences, and the last digit where
//!   points are rounded;
//! - the two cases of [`the_script_is_stricter_past_200_closes_and_switched_on_late`];
//! - a broker's orders, which a script is asked about but never holds back.
//!
//! The rows are the decisions of `crates/paper/src/trading_lock/cutoff_tests.rs`.
//! What it reads in the lock's report, the rule and the size allowed now, a
//! script has no place for. Its other two cases decide no order. A rules file
//! that lacks the cutoff or holds no time: a script's list has a file of its own
//! (`crates/stores/src/watched_locks_tests.rs`), and a time it cannot read is
//! below. A later time that loosens: once the day has a trade, every change of a
//! script that counts waits for the next session date, an earlier time too;
//! before that it holds at once (`crates/session/src/lock_watch/counting_tests.rs`).

use quantick_engine::civil::TzOffset;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::account::EntryRefusal;
use quantick_paper::fake_broker::{TradeMode, broker};
use quantick_paper::report::SessionSource;
use quantick_paper::trading_lock::{ClockTime, CutoffRule, LockMode, LockRules};
use quantick_sources::feed_event::FeedEvent;
use quantick_trading::{Bracket, OrderIntent, VenueEvent};
use rust_decimal::Decimal;
use serde_json::json;

use super::lock_calls_tests::Host;
use super::lock_count_tests::healthy;
use super::*;

const FILE_NAME: &str = "cutoff.js";
const CUTOFF: &str = r#"
lock("Cutoff", { standing: true }, (ask) => {
  // A stop moved away or taken off is no entry: the cutoff lets it go.
  if (ask.kind === "position_stop" || ask.kind === "order_stop") return;
  const say = (why) => (onlyWarn ? { warn: why } : { refuse: why });
  // Times compare as text, so "9:30" would come after "12:00".
  if (!/^([01][0-9]|2[0-3]):[0-5][0-9]$/.test(from)) return say(`From must be a time like 12:00, not ${from}`);
  if (ask.day.unknown) return say(`the day is not known: ${ask.day.unknown}`);
  const closes = ask.day.closes;
  if (closes.unknown) return say(`the closes are not known: ${closes.unknown}`);

  const down = (close) => whenDown && Number(close.dayResult) < 0;
  const lost = (close) => whenLastLost && Number(close.positionResult) < 0;
  // The first one the time was reached on: a later gain lifts nothing.
  const first = closes.find((close) => close.until >= from && (down(close) || lost(close)));
  if (!first) return;
  // An average price has many digits; the trader reads two.
  const points = (text) => String(Number(Number(text).toFixed(2)));
  const why = [];
  if (down(first)) why.push(`the day is at ${points(first.dayResult)} pts`);
  if (lost(first)) why.push(`the last position lost ${points(-first.positionResult)} pts`);
  return say(`from ${from} ${why.join(" and ")} - no entries until tomorrow`);
});
const from = input.string("From", "12:00");
const whenDown = input.bool("While the day is down", true);
const whenLastLost = input.bool("While the last position lost", true);
const onlyWarn = input.bool("Only warn", false);
"#;

const MINUTE: i64 = 60_000;
/// 2026-12-28 at midnight, UTC.
const MIDNIGHT: i64 = 1_798_416_000_000;
/// Where every position is opened, but on a random day.
const PRICE: i64 = 100_000;
const HOME_ZONE: i32 = -180;

/// The cutoff as the trader sets it.
#[derive(Debug, Clone, Copy)]
struct Setting {
    on: bool,
    from: ClockTime,
    when_down: bool,
    when_last_lost: bool,
    only_warn: bool,
}

const BOTH: Setting = Setting {
    on: true,
    from: ClockTime::hm(12, 0),
    when_down: true,
    when_last_lost: true,
    only_warn: false,
};

/// What came of one act: whether the lock refused it, and what was said.
#[derive(Debug, PartialEq, Eq)]
struct Told {
    refused: bool,
    said: String,
}

/// One of the two apps.
struct App {
    host: Host,
    home: ScratchDir,
    native: bool,
    /// The tab traded on.
    tab: usize,
    /// Minutes east of UTC.
    zone: i32,
    /// The time its lock goes by; a live tab's is the wall clock.
    now_ms: i64,
    /// The wall clock while a recording plays.
    wall_ms: Option<i64>,
    price: i64,
    prints: u64,
    printed_ms: i64,
}

impl App {
    fn open(native: bool, setting: Setting, zone: i32) -> Self {
        let home = ScratchDir::new("cutoff-script");
        let mut host = Host::open(&home);
        host.desk.runtime.tz = TzOffset::new(zone);
        if !native {
            let save = json!({ "name": FILE_NAME, "source": CUTOFF, "role": "lock" });
            let watch = json!({ "script": FILE_NAME });
            (host.invoke("script.save", &save)).expect("saved");
            (host.invoke("trade.lock.script.watch", &watch)).expect("watched");
        }
        let mut app = Self {
            host,
            home,
            native,
            tab: 0,
            zone,
            now_ms: 0,
            wall_ms: None,
            price: PRICE,
            prints: 0,
            printed_ms: 0,
        };
        app.set(setting);
        app
    }

    fn set(&mut self, setting: Setting) {
        if self.native {
            let rules = LockRules {
                mode: if setting.only_warn {
                    LockMode::Warn
                } else {
                    LockMode::Refuse
                },
                cutoff: CutoffRule {
                    enabled: setting.on,
                    at: setting.from,
                    when_day_negative: setting.when_down,
                    when_last_trade_lost: setting.when_last_lost,
                },
                ..LockRules::default()
            };
            (self.host.desk.runtime.lock.handle.set_rules(rules)).expect("valid");
        } else {
            let flag = |value: bool| json!({ "type": "bool", "value": value });
            let from = json!({ "type": "str", "value": setting.from.to_string() });
            for (call, input) in [
                (
                    "trade.lock.script.inputs.set",
                    json!({ "script": FILE_NAME, "values": {
                        "From": from,
                        "While the day is down": flag(setting.when_down),
                        "While the last position lost": flag(setting.when_last_lost),
                        "Only warn": flag(setting.only_warn),
                    }}),
                ),
                (
                    "trade.lock.script.count",
                    json!({ "script": FILE_NAME, "counts": setting.on }),
                ),
            ] {
                if let Err(refused) = self.host.invoke(call, &input) {
                    panic!("{call}: {refused:?}");
                }
            }
        }
    }

    /// Trade on a recording from here on, beside the live tab.
    fn play_a_recording(&mut self) {
        self.wall_ms = Some(self.now_ms);
        let desk = &mut self.host.desk;
        let plan = desk.runtime.tabs.plan_open();
        let mut tab = tab_in(&desk.dir, "recording", 20);
        let account: &mut PaperAccount = tab.paper.account_mut().borrow_mut();
        account.set_session_source(SessionSource::Replay);
        desk.runtime.tabs.append(plan, tab);
        self.tab = 1;
        self.printed_ms = 0;
    }

    fn account(&mut self) -> &mut PaperAccount {
        let tab = self.host.desk.runtime.tabs.runtime_mut(self.tab);
        tab.paper.account_mut().borrow_mut()
    }

    /// One print of the tab at `price`, now.
    fn print(&mut self, price: i64) {
        self.price = price;
        self.prints += 1;
        // The market's time goes on, also when the clock is set back.
        self.printed_ms = self.now_ms.max(self.printed_ms + 1);
        crate::metrics::pin_wall_clock(Some(self.wall_ms.unwrap_or(self.now_ms)));
        let print = Trade {
            agg_id: self.prints,
            timestamp_ms: self.printed_ms,
            price: Decimal::from(price),
            quantity: Decimal::ONE,
            side: Side::Buy,
        };
        let runtime = &mut self.host.desk.runtime;
        let tab = runtime.tabs.runtime_mut(self.tab);
        tab.port.events.push_back(FeedEvent::LiveBatch(vec![print]));
        runtime.drain_tabs(&test_config());
    }

    /// Until no lock is being asked what stands.
    fn wait_for_the_look(&mut self, deadline: Instant) {
        let runtime = &mut self.host.desk.runtime;
        crate::metrics::pin_wall_clock(Some(self.wall_ms.unwrap_or(self.now_ms)));
        while runtime.watched_locks.counting().looking() {
            assert!(Instant::now() < deadline, "no answer came");
            std::thread::sleep(Duration::from_millis(1));
            runtime.drain_tabs(&test_config());
        }
    }

    /// The clock reads `hour`:`minute` in the app's zone, `day` days after the
    /// first, and a print comes.
    fn at(&mut self, day: i64, hour: i64, minute: i64) {
        let local = MIDNIGHT + (day * 1_440 + hour * 60 + minute) * MINUTE;
        self.now_ms = local - i64::from(self.zone) * MINUTE;
        self.print(self.price);
    }

    fn restart(&mut self) {
        self.host.restart(&self.home);
        self.print(self.price);
    }

    /// The script's sentences name their lock; the rest is the same.
    fn told(&self, refused: bool, said: &str) -> Told {
        let said = if self.native {
            said.to_owned()
        } else {
            said.replace("Cutoff: ", "")
        };
        Told { refused, said }
    }

    /// Send an order, then the print that fills it.
    fn send(
        &mut self,
        order: impl FnOnce(&mut PaperAccount) -> Result<Vec<VenueEvent>, EntryRefusal>,
    ) -> Told {
        let account = self.account();
        let _ = account.take_toast();
        let sent = order(account);
        let said = account.take_toast().unwrap_or_default();
        let told = match sent {
            Ok(_) => self.told(false, &said),
            Err(EntryRefusal::Lock(why)) => {
                let rule = if self.native { "cutoff" } else { "script_lock" };
                assert_eq!(why.rule.id, rule, "{}", why.sentence);
                self.told(true, &why.sentence)
            }
            Err(other) => panic!("{other:?}"),
        };
        self.print(self.price);
        told
    }

    fn market(&mut self, side: Side, quantity: i64) -> Told {
        self.send(|account| {
            account.try_place_intent(OrderIntent::market(side, Decimal::from(quantity)))
        })
    }

    /// A new entry that never fills, taken back if it went.
    fn probe(&mut self) -> Told {
        let far = Decimal::from(self.price - 5_000);
        let told = self.send(|account| {
            account.try_place_intent(OrderIntent::limit(Side::Buy, Decimal::ONE, far))
        });
        self.account().cancel_all_orders();
        told
    }

    /// One contract of the position closes `points` from where it was opened.
    fn close_one(&mut self, points: i64) {
        self.print(PRICE + points);
        let held = self.position().map_or(Decimal::ZERO, |(_, held)| held);
        self.account().close_half(Decimal::ONE);
        self.print(PRICE + points);
        let left = self.position().map_or(Decimal::ZERO, |(_, left)| left);
        assert_eq!(left, held - Decimal::ONE);
    }

    /// The day so far: each close with the minute after 09:00 its position was
    /// opened at; those of one minute are parts of one position.
    fn trade(&mut self, closes: &[(i64, i64)]) {
        for position in closes.chunk_by(|one, next| one.0 == next.0) {
            self.price = PRICE;
            self.at(0, 9, position[0].0);
            let contracts = i64::try_from(position.len()).expect("a few");
            assert!(!self.market(Side::Buy, contracts).refused);
            for (_, points) in position {
                self.now_ms += MINUTE;
                self.close_one(*points);
            }
        }
        let counted: Decimal = (self.account().venue().closed_trades().iter())
            .map(|trade| trade.pnl_points)
            .sum();
        let expected: i64 = closes.iter().map(|(_, points)| points).sum();
        assert_eq!(counted, Decimal::from(expected), "the day meant");
    }

    fn position(&mut self) -> Option<(Side, Decimal)> {
        let open = self.account().venue().position()?;
        Some((open.side, open.quantity))
    }

    /// Everything the orders came to.
    fn state(&mut self) -> String {
        let venue = self.account().venue();
        format!(
            "{:?} {:?} {:?}",
            venue.position(),
            venue.working_orders(),
            venue.closed_trades()
        )
    }
}

/// What the entry buttons of the tab in view show, a second later in both apps
/// and the script asked in that second.
fn buttons(apps: &mut [App; 2]) -> [(bool, Option<String>, String); 2] {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        for app in &mut *apps {
            // One begun on the step before knows nothing of this second.
            app.wait_for_the_look(deadline);
            app.now_ms += 1_000;
            app.print(app.price);
            app.wait_for_the_look(deadline);
        }
        // One that got no core in time says nothing: ask again.
        let counting = apps[1].host.desk.runtime.watched_locks.counting();
        if matches!(counting.standing()[..], [(_, Some(Ok(_)))]) {
            break;
        }
    }
    apps.each_ref().map(|app| {
        let bar = app.host.desk.runtime.active_tab().paper.trade_bar("");
        // Each names its rule first.
        let same = |text: String| {
            text.replace("lock script rule - Cutoff: ", "rule - ")
                .replace("no entries after cutoff rule - ", "rule - ")
        };
        (bar.rule_locked, bar.blocked.map(same), same(bar.buy.hover))
    })
}

/// `day` lived by both apps; what each step told, the same in both.
fn both<T: PartialEq + std::fmt::Debug>(
    name: &str,
    setting: Setting,
    zone: i32,
    day: impl Fn(&mut App) -> T,
) -> T {
    let lived = |native| day(&mut App::open(native, setting, zone));
    let [native, script] = [true, false].map(lived);
    assert_eq!(native, script, "{name}: the cutoff, the script");
    script
}

/// A row: its name, the setting, the closes, the time and the verdict.
type Case<'a> = (&'a str, Setting, &'a [(i64, i64)], (i64, i64), &'a str);

#[test]
fn the_script_decides_every_case_of_the_cutoff_as_it_does() {
    let _healthy = healthy();
    let day_alone = Setting {
        when_last_lost: false,
        ..BOTH
    };
    let last_alone = Setting {
        when_down: false,
        ..BOTH
    };
    let neither = Setting {
        when_down: false,
        ..day_alone
    };
    let off = Setting { on: false, ..BOTH };
    let warn = Setting {
        only_warn: true,
        ..BOTH
    };
    let down: &[(i64, i64)] = &[(0, -100)];
    let up_last_lost: &[(i64, i64)] = &[(0, 300), (20, -100)];
    let down_last_won: &[(i64, i64)] = &[(0, -300), (20, 100)];
    let partials: &[(i64, i64)] = &[(0, 200), (0, -150)];
    let noon = (12, 0);
    #[rustfmt::skip]
    let cases: [Case<'_>; 12] = [
        ("before 12:00, a day down", BOTH, down, (11, 59), "goes"),
        ("12:00, a day down", BOTH, down, noon, "refused"),
        ("12:00, up but the last position lost", BOTH, up_last_lost, noon, "refused"),
        ("12:00, up and the last position won", BOTH, partials, noon, "goes"),
        ("both conditions off", neither, down, noon, "goes"),
        ("the rule off", off, down, noon, "goes"),
        ("day alone, up but the last lost", day_alone, up_last_lost, noon, "goes"),
        ("day alone, down though the last won", day_alone, down_last_won, noon, "refused"),
        ("last alone, down though the last won", last_alone, down_last_won, noon, "goes"),
        ("last alone, up but the last lost", last_alone, up_last_lost, noon, "refused"),
        ("no close yet", BOTH, &[], noon, "goes"),
        ("warn mode says it", warn, down, noon, "warned"),
    ];
    for (name, setting, closes, (hour, minute), want) in cases {
        let (sim, demo) = both(name, setting, HOME_ZONE, |app| {
            app.trade(closes);
            app.at(0, hour, minute);
            let sim = app.market(Side::Buy, 1);
            let (venue, _script) = broker(TradeMode::Demo);
            app.account().attach_broker(venue);
            (sim, app.market(Side::Buy, 1))
        });
        let verdict = match &sim {
            Told { refused: true, .. } => "refused",
            Told { said, .. } if said.contains("lock warning") => "warned",
            _ => "goes",
        };
        assert_eq!(verdict, want, "{name}: {sim:?}");
        assert!(!demo.refused, "{name}: DEMO has no simulator day");
    }
}

/// The time is reached, and lifted by nothing, while nobody presses an order.
#[test]
fn it_trips_with_no_order_pressed_and_stands_through_a_gain_and_a_restart() {
    let _healthy = healthy();
    let why = "from 12:00 the day is at -300 pts and the last position lost 300 pts - no entries until tomorrow";
    for restart in [None, Some((12, 10)), Some((12, 25))] {
        let name = format!("restarted at {restart:?}");
        let first = both(&name, BOTH, HOME_ZONE, |app| {
            app.at(0, 11, 0);
            assert!(!app.market(Side::Buy, 2).refused);
            app.at(0, 12, 5);
            app.close_one(-300);
            if restart == Some((12, 10)) {
                // Flat, or the simulator would open without the position.
                app.close_one(-300);
                app.at(0, 12, 10);
                app.restart();
            } else {
                app.at(0, 12, 20);
                app.close_one(700);
            }
            if restart == Some((12, 25)) {
                app.at(0, 12, 25);
                app.restart();
            }
            app.at(0, 12, 30);
            app.market(Side::Buy, 1)
        });
        assert_eq!((first.refused, first.said.as_str()), (true, why), "{name}");
    }
    // Closed before the time and opened after it.
    let first = both("shut at 12:00", BOTH, HOME_ZONE, |app| {
        app.trade(&[(0, -300)]);
        app.at(0, 11, 30);
        app.now_ms += 60 * MINUTE;
        app.restart();
        app.market(Side::Buy, 1)
    });
    assert_eq!((first.refused, first.said.as_str()), (true, why));
}

/// A position opened before midnight counts on the day it closes; the next
/// midnight lifts the cutoff, in the zone the trader reads.
#[test]
fn a_day_ends_at_midnight_in_its_zone_and_a_recording_has_its_own() {
    let _healthy = healthy();
    for zone in [HOME_ZONE, 540, 330] {
        for recorded in [false, true] {
            let name = format!("{zone} minutes east, recorded: {recorded}");
            let refused = both(&name, BOTH, zone, |app| {
                if recorded {
                    app.trade(&[(0, -100)]);
                    app.at(0, 13, 0);
                    app.play_a_recording();
                }
                app.price = PRICE;
                app.at(0, 23, 30);
                assert!(!app.market(Side::Buy, 1).refused);
                app.at(1, 0, 5);
                app.close_one(-50);
                let mut told = Vec::new();
                for (day, hour, minute) in [(1, 11, 59), (1, 12, 0), (1, 23, 59), (2, 0, 0)] {
                    app.at(day, hour, minute);
                    told.push(app.probe());
                }
                if recorded {
                    // The live day tripped before it all, and still stands.
                    app.tab = 0;
                    assert!(app.probe().refused);
                }
                told
            });
            let refused: Vec<bool> = refused.iter().map(|told| told.refused).collect();
            assert_eq!(refused, [false, true, true, false], "{name}");
        }
    }
}

/// What is done to an account, and whether it was.
type Exit = (
    &'static str,
    fn(&mut PaperAccount),
    fn(&PaperAccount) -> bool,
);

fn held(account: &PaperAccount) -> Decimal {
    let open = account.venue().position();
    open.map_or(Decimal::ZERO, |open| open.quantity)
}

/// The one entry resting.
fn resting(account: &PaperAccount) -> Option<&quantick_trading::Order> {
    (account.working_orders().iter()).find(|order| !order.is_protective())
}

fn stop_position(account: &mut PaperAccount, away: Option<i64>) {
    let stop = away.map(|away| Decimal::from(PRICE - away));
    (account.set_position_bracket(stop, None)).expect("a stop is no entry");
}

fn position_stop(account: &PaperAccount) -> Option<Decimal> {
    account.venue().position()?.stop_loss
}

fn stop_order(account: &mut PaperAccount, away: i64) {
    let id = resting(account).expect("it rests").id;
    let stop = Bracket::whole(Some(Decimal::from(PRICE - away)), None);
    (account.set_order_bracket(id, stop)).expect("a stop is no entry");
}

fn order_stop(account: &PaperAccount) -> Option<Decimal> {
    resting(account)?.bracket.stop_loss()
}

fn sell(account: &mut PaperAccount, quantity: i64) {
    let order = OrderIntent::market(Side::Sell, Decimal::from(quantity));
    account.try_place_intent(order).expect("it only reduces");
}

/// Two contracts are held, stopped 500 away, and an entry rests 1,000 away,
/// stopped at 1,200.
const EXITS: [Exit; 11] = [
    (
        "a close",
        |a| drop(a.close_position()),
        |a| held(a).is_zero(),
    ),
    (
        "a flatten",
        |a| drop(a.flatten()),
        |a| held(a).is_zero() && resting(a).is_none(),
    ),
    (
        "a part closed",
        |a| drop(a.close_half(Decimal::ONE)),
        |a| held(a) == Decimal::ONE,
    ),
    ("a sell of one", |a| sell(a, 1), |a| held(a) == Decimal::ONE),
    ("a sell of all", |a| sell(a, 2), |a| held(a).is_zero()),
    (
        "a cancel",
        |a| drop(a.cancel_all_orders()),
        |a| resting(a).is_none() && held(a) == Decimal::TWO,
    ),
    (
        "a closer stop",
        |a| stop_position(a, Some(200)),
        |a| position_stop(a) == Some(Decimal::from(PRICE - 200)),
    ),
    (
        "a farther stop",
        |a| stop_position(a, Some(800)),
        |a| position_stop(a) == Some(Decimal::from(PRICE - 800)),
    ),
    (
        "no stop",
        |a| stop_position(a, None),
        |a| position_stop(a).is_none(),
    ),
    (
        "a closer stop on the order",
        |a| stop_order(a, 1_100),
        |a| order_stop(a) == Some(Decimal::from(PRICE - 1_100)),
    ),
    (
        "a farther stop on the order",
        |a| stop_order(a, 1_300),
        |a| order_stop(a) == Some(Decimal::from(PRICE - 1_300)),
    ),
];

#[test]
fn every_exit_and_every_stop_goes_while_it_stands() {
    let _healthy = healthy();
    for (name, exit, done) in EXITS {
        both(name, BOTH, HOME_ZONE, |app| {
            app.at(0, 11, 0);
            assert!(!app.market(Side::Buy, 3).refused);
            stop_position(app.account(), Some(500));
            let entry = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(PRICE - 1_000))
                .with_bracket(Bracket::whole(Some(Decimal::from(PRICE - 1_200)), None));
            assert!(!app.send(|account| account.try_place_intent(entry)).refused);
            app.at(0, 12, 5);
            app.close_one(-300);
            app.print(PRICE);
            assert!(app.market(Side::Buy, 1).refused);
            assert!(!done(app.account()), "{name}: not yet");
            exit(app.account());
            app.print(PRICE);
            assert!(done(app.account()), "{name}");
            app.state()
        });
    }
}

/// #2758: a sell of two rests over two held; one or both are closed by hand,
/// then the price reaches it. It takes what is still held and opens nothing.
#[test]
fn an_exit_larger_than_what_is_left_opens_nothing_while_it_stands() {
    let _healthy = healthy();
    for closed in [1, 2] {
        let name = format!("{closed} closed by hand");
        both(&name, BOTH, HOME_ZONE, |app| {
            app.at(0, 11, 0);
            assert!(!app.market(Side::Buy, 3).refused);
            app.at(0, 12, 5);
            app.close_one(-300);
            let exit = OrderIntent::limit(Side::Sell, Decimal::TWO, Decimal::from(PRICE + 400));
            let told = app.send(|account| account.try_place_intent(exit));
            assert!(!told.refused, "it only reduces: {told:?}");
            for _ in 0..closed {
                app.close_one(100);
            }
            let rests = resting(app.account()).is_some();
            assert_eq!(rests, closed == 1, "{name}: gone with the position");
            for _ in 0..2 {
                app.print(PRICE + 401);
                assert_eq!(app.position(), None, "{name}: it opened");
            }
            assert!(app.account().working_orders().is_empty(), "{name}");
            app.state()
        });
    }
}

/// One step of a random day.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// The clock moves by these minutes and the price by these points.
    Wait(i64, i64),
    Zone(i32),
    Restart,
    Market(Side, i64),
    /// Resting this far away, its stop as far again, none beside the other side.
    Limit(Side, i64, i64),
    Reprice(i64),
    Reverse,
    CloseOne,
    Close,
    Flatten,
    Cancel,
    /// The position's stop this far from its entry.
    Stop(i64),
}

impl App {
    /// Take `step`; `None` when it does not apply. An exit that does not go
    /// fails here.
    fn take(&mut self, step: Step) -> Option<Told> {
        let held = self.position();
        let away = |side: Side, points: i64| if side == Side::Buy { -points } else { points };
        let went = Some(Told {
            refused: false,
            said: String::new(),
        });
        match step {
            Step::Wait(minutes, points) => {
                self.now_ms += minutes * MINUTE;
                self.print(self.price + points);
                None
            }
            Step::Zone(minutes) => {
                self.host.desk.runtime.tz = TzOffset::new(minutes);
                self.print(self.price);
                None
            }
            Step::Restart => {
                self.restart();
                None
            }
            Step::Market(side, quantity) => {
                let size = Some(Decimal::from(quantity));
                let grows = self.account().grows_exposure(side, size, None, false);
                let told = self.market(side, quantity);
                assert!(grows || !told.refused, "a reduction: {told:?}");
                Some(told)
            }
            Step::Limit(side, quantity, points) => {
                held.is_none_or(|(open, _)| open == side).then(|| {
                    let price = self.price + away(side, points);
                    let stop = Decimal::from(price + away(side, points));
                    let order =
                        OrderIntent::limit(side, Decimal::from(quantity), Decimal::from(price))
                            .with_bracket(Bracket::whole(Some(stop), None));
                    self.send(|account| account.try_place_intent(order))
                })
            }
            Step::Reprice(points) => {
                let resting = (self.account().working_orders().iter())
                    .find(|order| !order.is_protective())
                    .map(|order| (order.id, order.side))
                    .filter(|(_, side)| held.is_none_or(|(open, _)| open == *side));
                let (id, side) = resting?;
                let price = Decimal::from(self.price + away(side, points));
                let account = self.account();
                let _ = account.take_toast();
                let refused = account.amend_order_price(id, price).is_empty();
                let said = account.take_toast().unwrap_or_default();
                self.print(self.price);
                Some(self.told(refused, &said))
            }
            Step::Reverse => {
                held?;
                Some(self.send(|account| account.try_reverse_position(Bracket::none())))
            }
            Step::CloseOne => {
                let (_, quantity) = held?;
                self.account().close_half(Decimal::ONE);
                self.print(self.price);
                let left = self.position().map_or(Decimal::ZERO, |(_, left)| left);
                assert!(left < quantity, "a part closes");
                went
            }
            Step::Close | Step::Flatten => {
                held?;
                let account = self.account();
                if matches!(step, Step::Close) {
                    account.close_position();
                } else {
                    account.flatten();
                }
                self.print(self.price);
                assert_eq!(self.position(), None, "{step:?}");
                went
            }
            Step::Cancel => {
                let resting = !self.account().working_orders().is_empty();
                self.account().cancel_all_orders();
                assert!(self.account().working_orders().is_empty());
                went.filter(|_| resting)
            }
            Step::Stop(points) => {
                let (side, _) = held?;
                let entry = self.account().venue().position()?.avg_price;
                let stop = entry + Decimal::from(away(side, points));
                let set = self.account().set_position_bracket(Some(stop), None);
                assert!(set.is_ok(), "a stop is no entry: {set:?}");
                // The market may be past it already: then the venue rejects it.
                let took = position_stop(self.account()) == Some(stop);
                let price = Decimal::from(self.price);
                let ahead = if side == Side::Buy {
                    stop < price
                } else {
                    stop > price
                };
                assert!(took || !ahead, "{step:?}: {set:?}");
                self.print(self.price);
                went.filter(|_| took)
            }
        }
    }
}

/// Each kind of exit is held one by one in
/// [`every_exit_and_every_stop_goes_while_it_stands`]; here they come as they come.
/// An opposite limit placed or moved beside a position is left out (#2758).
#[test]
fn random_days_are_the_same_order_by_order() {
    let _healthy = healthy();
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut pick = |most: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        i64::try_from(seed >> 33).expect("31 bits") % most
    };
    let (mut refused, mut went, mut exits, mut held) = (0, 0, 0, 0);
    for round in 0..24 {
        let start = pick(24 * 60);
        let from = (start + pick(240)) % (24 * 60) * MINUTE;
        let setting = Setting {
            on: true,
            from: ClockTime::from_ms(from, TzOffset::default()),
            when_down: pick(4) != 0,
            when_last_lost: pick(4) != 0,
            only_warn: pick(6) == 0,
        };
        let mut apps = [true, false].map(|native| App::open(native, setting, HOME_ZONE));
        for app in &mut apps {
            app.at(0, start / 60, start % 60);
        }
        for number in 0..50 {
            let side = if pick(2) == 0 { Side::Buy } else { Side::Sell };
            let step = match pick(28) {
                0..8 => Step::Wait(pick(40), pick(81) - 40),
                8 => Step::Wait(-pick(90), pick(81) - 40),
                9 => Step::Zone(i32::try_from(pick(25) - 12).expect("small") * 60),
                10 => Step::Restart,
                11..17 => Step::Market(side, 1 + pick(3)),
                17..20 => Step::Limit(side, 1 + pick(2), 10 + pick(40)),
                20..22 => Step::Reprice(10 + pick(40)),
                22 => Step::Reverse,
                23..25 => Step::CloseOne,
                25 if pick(2) == 0 => Step::Close,
                25 => Step::Flatten,
                26 => Step::Cancel,
                _ => Step::Stop(20 + pick(80)),
            };
            let name = format!("round {round}, step {number}, {step:?}, {setting:?}");
            let stands = matches!(apps[0].account().lock_standing(), Answer::Refuse(_));
            let [native, script] = apps.each_mut().map(|app| (app.take(step), app.state()));
            assert_eq!(native, script, "{name}: the cutoff, the script");
            let [shown, by_script] = buttons(&mut apps);
            assert_eq!(shown, by_script, "{name}: the buttons");
            held += u32::from(shown.0);
            let Some(told) = native.0 else {
                continue;
            };
            let exit = !matches!(
                step,
                Step::Market(..) | Step::Limit(..) | Step::Reprice(_) | Step::Reverse
            );
            refused += u32::from(told.refused);
            went += u32::from(!told.refused && !exit);
            exits += u32::from(exit && stands);
        }
    }
    assert!(
        refused > 50 && went > 50 && exits > 5 && held > 50,
        "{refused} refused, {went} went, {exits} exits while it stood, buttons held {held} times"
    );
}

/// A script is told no closes on a day of more than 200, so it refuses rather
/// than guess. And switched on after a trade it counts at once, where the
/// cutoff waits for the next session date.
#[test]
fn the_script_is_stricter_past_200_closes_and_switched_on_late() {
    let _healthy = healthy();
    for native in [true, false] {
        let mut app = App::open(native, BOTH, HOME_ZONE);
        app.at(0, 9, 0);
        assert!(!app.market(Side::Buy, 210).refused);
        for _ in 0..200 {
            app.close_one(1);
        }
        assert!(!app.probe().refused, "200 closes");
        app.close_one(1);
        let told = app.probe();
        assert_eq!(told.refused, !native, "201 closes");
        assert_eq!(told.said.contains("the closes are not known"), !native);

        let off = Setting { on: false, ..BOTH };
        let mut app = App::open(native, off, HOME_ZONE);
        app.trade(&[(0, -100)]);
        app.at(0, 12, 30);
        app.set(BOTH);
        assert_eq!(app.probe().refused, !native, "switched on after a loss");
        app.at(1, 9, 0);
        app.print(PRICE);
        assert!(!app.market(Side::Buy, 1).refused);
        app.close_one(-100);
        app.at(1, 12, 0);
        assert!(app.probe().refused, "the next date");
    }
}

/// The trading lock refuses such a setting; a script's text input takes any
/// words, so the script has to check them itself.
#[test]
fn a_time_that_is_none_is_taken_and_then_refuses_every_entry() {
    let _healthy = healthy();
    let mut app = App::open(false, BOTH, HOME_ZONE);
    for (from, refuses) in [("noon", true), ("9:30", true), ("09:30", false)] {
        let input = json!({ "script": FILE_NAME, "values": {
            "From": { "type": "str", "value": from },
        }});
        (app.host.invoke("trade.lock.script.inputs.set", &input)).expect("any text");
        app.at(0, 9, 0);
        let told = app.probe();
        assert_eq!(told.refused, refuses, "{from}");
        assert_eq!(told.said.contains("must be a time"), refuses, "{told:?}");
    }
}
