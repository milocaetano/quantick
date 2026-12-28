//! Throwaway: cases beside the ones under test, and the tests run over broken
//! copies of the script and of the cutoff. Each test ends in a report.

use std::cell::Cell;
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};

use quantick_paper::broken;
use quantick_paper::route::Route;
use quantick_paper::trading_lock::RouteAsset;
use quantick_trading::Command;

use super::*;

thread_local!(static CHANGE: Cell<(&'static str, &'static str)> = const { Cell::new(("", "")) });

/// The script, with this thread's change made.
pub(super) fn source() -> String {
    let (from, to) = CHANGE.get();
    if from.is_empty() {
        return CUTOFF.to_owned();
    }
    assert!(CUTOFF.contains(from), "no such text: {from}");
    CUTOFF.replace(from, to)
}

fn caught<T>(run: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|panic| {
        let text = (panic.downcast_ref::<String>().cloned())
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_default();
        text.replace('\n', " ").chars().take(230).collect()
    })
}

type Test = (&'static str, fn());

const TESTS: [Test; 7] = [
    (
        "table",
        the_script_decides_every_case_of_the_cutoff_as_it_does,
    ),
    (
        "restart",
        it_trips_with_no_order_pressed_and_stands_through_a_gain_and_a_restart,
    ),
    (
        "midnight",
        a_day_ends_at_midnight_in_its_zone_and_a_recording_has_its_own,
    ),
    ("exits", every_exit_and_every_stop_goes_while_it_stands),
    ("random", random_days_are_the_same_order_by_order),
    (
        "resting-exit",
        an_exit_left_resting_opens_a_position_only_under_the_script,
    ),
    (
        "bad-time",
        a_time_that_is_none_is_taken_and_then_refuses_every_entry,
    ),
];

/// Each test under test, and what it says when it fails.
fn run_all(name: &str, report: &mut Vec<String>) {
    let mut red = Vec::new();
    let mut why = Vec::new();
    for (test, run) in TESTS {
        let started = Instant::now();
        if let Err(text) = caught(run) {
            red.push(test);
            why.push(format!("      {test}: {text}"));
        }
        if name == "none" {
            why.push(format!("      {test} took {:?}", started.elapsed()));
        }
    }
    let word = if red.is_empty() { "MISSED" } else { "caught" };
    report.push(format!("RPT {word} | {name} | {}", red.join(", ")));
    report.extend(why);
}

const SCRIPT: [(&str, &str, &str); 18] = [
    ("none", "", ""),
    (
        "later than, not from",
        "close.until >= from",
        "close.until > from",
    ),
    (
        "no last-position condition",
        "const lost = (close) => whenLastLost &&",
        "const lost = (close) => false &&",
    ),
    (
        "no day condition",
        "const down = (close) => whenDown &&",
        "const down = (close) => false &&",
    ),
    (
        "the last close, not the first",
        "closes.find(",
        "closes.slice(-1).find(",
    ),
    (
        "the last past the time, not the first",
        "closes.find(",
        "[...closes].reverse().find(",
    ),
    (
        "the time it closed, not how long it stood",
        "close.until >= from",
        "close.time >= from",
    ),
    (
        "both conditions at once",
        "(down(close) || lost(close))",
        "(down(close) && lost(close))",
    ),
    (
        "a day at zero is down",
        "Number(close.dayResult) < 0",
        "Number(close.dayResult) <= 0",
    ),
    (
        "a position at zero lost",
        "Number(close.positionResult) < 0",
        "Number(close.positionResult) <= 0",
    ),
    (
        "a new price is no entry",
        " && ask.kind !== \"reprice\"",
        "",
    ),
    (
        "stops are judged too",
        "if (ask.kind !== \"entry\" && ask.kind !== \"reprice\") return;",
        "",
    ),
    (
        "warn mode refuses",
        "onlyWarn ? { warn: why }",
        "false ? { warn: why }",
    ),
    (
        "the last part, not the position",
        "Number(close.positionResult) < 0",
        "Number(close.result) < 0",
    ),
    (
        "lifts when the clock is set back",
        "if (!first) return;",
        "if (!first || !(ask.clock >= from)) return;",
    ),
    (
        "the setting day-down is not read",
        "whenDown && Number",
        "Number",
    ),
    ("one digit", "toFixed(2)", "toFixed(1)"),
    (
        "not first in words",
        "if (down(first)) why.push(`the day is at ${points(first.dayResult)}",
        "if (down(first)) why.push(`the day is at ${points(ask.day.result)}",
    ),
];

#[test]
fn tester_broken_scripts() {
    let mut report = Vec::new();
    for (name, from, to) in SCRIPT {
        CHANGE.set((from, to));
        run_all(name, &mut report);
    }
    panic!("REPORT\n{}", report.join("\n"));
}

const NATIVE: [&str; 13] = [
    "native later than, not from",
    "native no last-position condition",
    "native no day condition",
    "native lifted by a gain",
    "native a day at zero is down",
    "native trips only at a close",
    "native trips only as time is told",
    "native stops are judged too",
    "native no cutoff on a recording",
    "native forgets the cutoff at a restart",
    "native leaves exits resting",
    "both the last part, not the position",
    "both a close does not know how long it stood",
];

#[test]
fn tester_broken_cutoff() {
    let mut report = Vec::new();
    for name in NATIVE {
        broken::set(name);
        run_all(name, &mut report);
    }
    broken::set("");
    panic!("REPORT\n{}", report.join("\n"));
}

struct Cases(Vec<String>);

impl Cases {
    fn case<T: Debug>(&mut self, name: &str, setting: Setting, day: impl Fn(&mut App) -> T) {
        let [native, script] = [true, false].map(|native| {
            caught(|| format!("{:?}", day(&mut App::open(native, setting, HOME_ZONE))))
        });
        if native == script {
            self.0.push(format!("RPT SAME | {name} | {native:?}"));
        } else {
            self.0.push(format!(
                "RPT DIFF | {name}\n      native {native:?}\n      script {script:?}"
            ));
        }
    }
}

fn short(told: &Told) -> String {
    let word = if told.refused { "REFUSED" } else { "went" };
    format!("{word}: {}", told.said)
}

fn dec(value: i64) -> Decimal {
    Decimal::from(value)
}

impl App {
    fn ask(&mut self) -> String {
        short(&self.probe())
    }

    fn another_live_tab(&mut self) {
        let desk = &mut self.host.desk;
        let plan = desk.runtime.tabs.plan_open();
        let tab = tab_in(&desk.dir, "another", 40);
        desk.runtime.tabs.append(plan, tab);
        self.tab = 1;
        self.printed_ms = 0;
        self.print(self.price);
    }

    /// A lost position of 100 at 09:0x.
    fn lose(&mut self) {
        self.at(0, 9, 0);
        assert!(!self.market(Side::Buy, 1).refused);
        self.close_one(-100);
        self.print(PRICE);
    }

    /// The recording goes to `hour` of its day.
    fn jump(&mut self, hour: i64) {
        let local = MIDNIGHT + hour * 60 * MINUTE;
        self.now_ms = local - i64::from(self.zone) * MINUTE;
        self.printed_ms = self.now_ms;
        self.prints += 1;
        let print = Trade {
            agg_id: self.prints,
            timestamp_ms: self.now_ms,
            price: dec(PRICE),
            quantity: Decimal::ONE,
            side: Side::Buy,
        };
        let runtime = &mut self.host.desk.runtime;
        let tab = runtime.tabs.runtime_mut(self.tab);
        tab.port.events.push_back(FeedEvent::Reset);
        tab.port
            .events
            .push_back(FeedEvent::Backfilled(vec![print]));
        runtime.drain_tabs(&test_config());
        self.price = PRICE;
    }

    /// The rule or the script, switched on or set to another time by hand.
    fn change(&mut self, from: ClockTime) {
        if self.native {
            let rules = LockRules {
                cutoff: CutoffRule {
                    enabled: true,
                    at: from,
                    when_day_negative: true,
                    when_last_trade_lost: true,
                },
                mode: LockMode::Refuse,
                ..LockRules::default()
            };
            (self.host.desk.runtime.lock.handle.set_rules(rules)).expect("valid");
            return;
        }
        for (call, input) in [
            (
                "trade.lock.script.inputs.set",
                json!({ "script": FILE_NAME, "values": {
                    "From": { "type": "str", "value": from.to_string() },
                }}),
            ),
            (
                "trade.lock.script.count",
                json!({ "script": FILE_NAME, "counts": true }),
            ),
        ] {
            if let Err(refused) = self.host.invoke(call, &input) {
                panic!("{call}: {refused:?}");
            }
        }
    }
}

#[test]
fn tester_cases() {
    let _healthy = healthy();
    let mut cases = Cases(Vec::new());
    cases.case("one millisecond before 12:00, then 12:00", BOTH, |app| {
        app.lose();
        app.at(0, 11, 59);
        app.now_ms += MINUTE - 1;
        app.print(PRICE);
        let before = app.ask();
        app.now_ms += 1;
        app.print(PRICE);
        (before, app.ask())
    });
    cases.case(
        "the losing close at 12:00 itself, and at 11:59 with no print after",
        BOTH,
        |app| {
            app.at(0, 11, 59);
            app.market(Side::Buy, 2);
            app.close_one(-100);
            let before = app.ask();
            app.at(0, 12, 0);
            app.close_one(-100);
            (before, app.ask())
        },
    );
    cases.case(
        "reverse, oversized sell, exact sell after 12:00",
        BOTH,
        |app| {
            app.lose();
            app.at(0, 11, 0);
            app.market(Side::Buy, 2);
            app.at(0, 12, 1);
            let turn = app.send(|account| account.try_reverse_position(Bracket::none()));
            let over = app.market(Side::Sell, 3);
            let held = app.position();
            let exact = app.market(Side::Sell, 2);
            (
                short(&turn),
                short(&over),
                held,
                short(&exact),
                app.position(),
            )
        },
    );
    for (side, away) in [(Side::Buy, 30), (Side::Sell, -30)] {
        cases.case(
            "a stop entry resting from before fills after 12:00",
            BOTH,
            |app| {
                app.lose();
                app.at(0, 11, 0);
                let order = OrderIntent::stop(side, dec(2), dec(PRICE + away));
                let sent = app.send(|account| account.try_place_intent(order));
                app.at(0, 12, 1);
                app.print(PRICE + 2 * away);
                let grown = app.market(side, 1);
                (short(&sent), app.position(), short(&grown), app.state())
            },
        );
    }
    cases.case(
        "a stop entry, a limit of the other side when flat, a flat-only one",
        BOTH,
        |app| {
            app.lose();
            app.at(0, 11, 0);
            app.market(Side::Buy, 2);
            app.at(0, 12, 1);
            [
                OrderIntent::stop(Side::Buy, dec(1), dec(PRICE + 30)),
                OrderIntent::limit(Side::Sell, dec(1), dec(PRICE + 30)).only_when_flat(),
                OrderIntent::limit(Side::Sell, dec(3), dec(PRICE + 30)),
                OrderIntent::limit(Side::Sell, dec(1), dec(PRICE + 30)),
            ]
            .map(|order| short(&app.send(|account| account.try_place_intent(order))))
        },
    );
    cases.case("a strategy's entry before and after 12:00", BOTH, |app| {
        app.lose();
        let order = || Command::PlaceMarket {
            side: Side::Buy,
            quantity: Decimal::ONE,
            bracket: Bracket::none(),
        };
        [(11, 59), (12, 0)].map(|(hour, minute)| {
            app.at(0, hour, minute);
            let told = format!("{:?}", app.account().apply_strategy_command(order()));
            app.print(PRICE);
            (told, app.position())
        })
    });
    cases.case(
        "two live charts, their parts one after the other",
        BOTH,
        |app| {
            app.at(0, 10, 0);
            app.market(Side::Buy, 2);
            app.another_live_tab();
            app.at(0, 10, 5);
            app.market(Side::Buy, 2);
            app.close_one(300);
            app.tab = 0;
            app.close_one(-100);
            app.tab = 1;
            app.close_one(20);
            let first = app.ask();
            app.at(0, 12, 0);
            let second = app.ask();
            app.tab = 0;
            app.close_one(-10);
            let lost = app.ask();
            app.tab = 1;
            app.print(PRICE);
            (first, second, lost, app.ask())
        },
    );
    cases.case("a recording jumps back, and ahead", BOTH, |app| {
        app.at(0, 9, 0);
        app.play_a_recording();
        app.at(0, 11, 0);
        app.market(Side::Buy, 1);
        app.close_one(-100);
        let mut told = vec![app.ask()];
        app.jump(13);
        app.print(PRICE);
        told.push(app.ask());
        app.jump(10);
        app.print(PRICE);
        told.push(app.ask());
        app.at(0, 12, 30);
        told.push(app.ask());
        app.market(Side::Buy, 1);
        app.close_one(-100);
        told.push(app.ask());
        told
    });
    cases.case(
        "a recording jumps with a losing position open",
        BOTH,
        |app| {
            app.at(0, 9, 0);
            app.play_a_recording();
            app.at(0, 11, 0);
            app.market(Side::Buy, 1);
            app.print(PRICE - 100);
            app.jump(13);
            app.print(PRICE);
            app.ask()
        },
    );
    cases.case("parts on two dates", BOTH, |app| {
        app.at(0, 23, 50);
        app.market(Side::Buy, 2);
        app.close_one(-300);
        let night = app.ask();
        app.at(1, 0, 5);
        app.close_one(50);
        app.at(1, 12, 0);
        (night, app.ask())
    });
    cases.case("a day at zero, a close at zero", BOTH, |app| {
        app.trade(&[(0, -100), (20, 100), (40, 0)]);
        app.at(0, 12, 0);
        app.ask()
    });
    for from in [ClockTime::hm(0, 0), ClockTime::hm(23, 59)] {
        cases.case("from 00:00 or 23:59", Setting { from, ..BOTH }, |app| {
            app.lose();
            let now = app.ask();
            app.at(0, 23, 58);
            let late = app.ask();
            app.at(0, 23, 59);
            let last = app.ask();
            app.at(1, 0, 0);
            (now, late, last, app.ask())
        });
    }
    for (few, name) in [
        (200, "200 closes, all gains"),
        (201, "201 closes, all gains"),
    ] {
        cases.case(name, BOTH, |app| {
            app.at(0, 9, 0);
            app.market(Side::Buy, 210);
            (0..few).for_each(|_| app.close_one(1));
            app.at(0, 10, 0);
            let before = app.ask();
            app.at(0, 12, 0);
            (before, app.ask())
        });
    }
    for (one, other) in [(7, 1), (5, 3), (3, 5), (299, 1)] {
        let name = format!("an average of {one} at the price and {other} a point over");
        cases.case(&name, BOTH, |app| {
            app.at(0, 11, 0);
            app.market(Side::Buy, one);
            app.print(PRICE + 1);
            app.market(Side::Buy, other);
            app.at(0, 12, 0);
            app.close_one(0);
            app.ask()
        });
    }
    cases.case(
        "an exit larger than what is left, placed after 12:00",
        BOTH,
        |app| {
            app.at(0, 11, 0);
            app.market(Side::Buy, 3);
            app.at(0, 12, 5);
            app.close_one(-300);
            app.print(PRICE);
            let exit = OrderIntent::limit(Side::Sell, dec(2), dec(PRICE + 50));
            let sent = short(&app.send(|account| account.try_place_intent(exit)));
            app.account().close_half(Decimal::ONE);
            app.print(PRICE);
            let left = app.position();
            app.print(PRICE + 60);
            (sent, left, app.position())
        },
    );
    cases.case(
        "an exit resting from before 12:00, the position closed at a loss after",
        BOTH,
        |app| {
            app.at(0, 11, 0);
            app.market(Side::Buy, 2);
            let exit = OrderIntent::limit(Side::Sell, dec(2), dec(PRICE + 50));
            let sent = short(&app.send(|account| account.try_place_intent(exit)));
            app.at(0, 12, 5);
            app.print(PRICE - 100);
            app.account().close_position();
            app.print(PRICE - 100);
            let left = app.position();
            app.print(PRICE + 60);
            (sent, left, app.position())
        },
    );
    let off = Setting { on: false, ..BOTH };
    cases.case("switched on at 12:30 of a day down", off, |app| {
        app.lose();
        app.at(0, 12, 30);
        let before = app.ask();
        app.change(ClockTime::hm(12, 0));
        let after = app.ask();
        app.at(0, 12, 31);
        let later = app.ask();
        app.at(1, 9, 0);
        app.market(Side::Buy, 1);
        app.close_one(-100);
        app.at(1, 12, 0);
        (before, after, later, app.ask())
    });
    for hour in [10, 15] {
        cases.case(
            "another time set at 11:00 of a day down, 10:00 or 15:00",
            BOTH,
            |app| {
                app.lose();
                app.at(0, 11, 0);
                app.change(ClockTime::hm(u16::try_from(hour).expect("small"), 0));
                let mut told = vec![app.ask()];
                app.at(0, 12, 0);
                told.push(app.ask());
                app.at(1, 9, 0);
                app.market(Side::Buy, 1);
                app.close_one(-100);
                for hour in [10, 12, 15] {
                    app.at(1, hour, 0);
                    told.push(app.ask());
                }
                told
            },
        );
        cases.case(
            "another time set on a quiet day, 10:00 or 15:00",
            BOTH,
            |app| {
                app.at(0, 8, 0);
                app.change(ClockTime::hm(u16::try_from(hour).expect("small"), 0));
                app.lose();
                [10, 12, 15].map(|hour| {
                    app.at(0, hour, 0);
                    app.ask()
                })
            },
        );
    }
    cases.case("DEMO with a loss of its own, 12:00", BOTH, |app| {
        app.lose();
        let trade = app.account().venue().closed_trades()[0].clone();
        let asset = app.account().lock_at().asset.to_owned();
        let at = RouteAsset {
            route: Route::Demo,
            asset: &asset,
        };
        app.host.desk.runtime.lock.handle.record_close(at, &trade);
        app.at(0, 12, 0);
        let (venue, _script) = broker(TradeMode::Demo);
        app.account().attach_broker(venue);
        short(&app.market(Side::Buy, 1))
    });
    panic!("REPORT\n{}", cases.0.join("\n"));
}

#[test]
fn tester_other_random_days() {
    let mut report = Vec::new();
    for seed in [1, 0x9E37_79B9_7F4A_7C15, 0xDEAD_BEEF_0BAD_F00D, 77] {
        let ran = caught(|| random_days(seed, 40));
        report.push(format!("RPT random {seed:x}: {ran:?}"));
    }
    panic!("REPORT\n{}", report.join("\n"));
}
