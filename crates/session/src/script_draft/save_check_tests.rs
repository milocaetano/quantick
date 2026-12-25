use super::*;
use crate::script_draft::{DraftInput, check};
use crate::strategies::LiveClose;
use quantick_engine::Bar;
use quantick_strategy::RepeatPolicy;
use quantick_strategy::script::ScriptPlacement;
use rust_decimal::Decimal;
use serde_json::json;

/// An engine whose source names its own cost: `<tenths> <bar>` spends that
/// many tenths of a fuel unit on every bar and throws on its line at `bar`,
/// counted from 0; `-` never throws.
struct Priced;

struct Price {
    tenths: u64,
    throws: Option<u64>,
}

impl ScriptRuntime for Priced {
    fn load(&self, source: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        // The host wraps the source in a first line of its own.
        let mut words = source.lines().nth(1).unwrap_or("").split(' ');
        let mut word = || words.next().and_then(|word| word.parse().ok());
        Ok(Box::new(Price {
            tenths: word().expect("a cost"),
            throws: word(),
        }))
    }
}

impl Script for Price {
    fn call(&mut self, _: &str, input: &Value, fuel: u64) -> Result<Value, ScriptFault> {
        let Some(bars) = input["bars"].as_array() else {
            let declared = json!({"kind": "indicator", "title": "Priced", "overlay": false});
            return Ok(json!({"declared": declared, "inputs": [], "plots": []}));
        };
        let first: u64 = (input["state"].as_str()).map_or(0, |text| text.parse().expect("a count"));
        let mut spent = 0;
        let mut next = first;
        for _ in bars {
            spent += self.tenths;
            if spent > fuel * 10 {
                return Err(ScriptFault::OutOfFuel);
            }
            if self.throws == Some(next) {
                return Err(ScriptFault::Thrown {
                    message: "boom".into(),
                    lines: vec![2],
                });
            }
            next += 1;
        }
        let results = vec![json!([[], [], null]); bars.len()];
        Ok(json!({"results": results, "state": next.to_string()}))
    }
}

fn history() -> Vec<HistoricalClose> {
    let price = Decimal::from(100);
    let bar = Bar {
        open: price,
        high: price,
        low: price,
        close: price,
        open_time: 1,
        close_time: 2,
        sell_volume: Decimal::ONE,
        buy_volume: Decimal::ONE,
        trade_count: 2,
    };
    (0..500)
        .map(|slot| HistoricalClose {
            close: LiveClose {
                bar: bar.clone(),
                poc: None,
                slot,
            },
            region: None,
        })
        .collect()
}

/// The bars a save's pass ran, or its fault as `CODE line`.
fn saved(source: &str) -> Result<usize, (String, Option<usize>)> {
    (check_save(source, &history(), &Priced))
        .map(|checked| checked.bars)
        .map_err(|fault| (fault.code, fault.line))
}

/// A light script runs all 500 bars. A slow one stops at the cap, sooner the
/// more a bar costs, and passes: every count here is the fuel's alone.
#[test]
fn a_slow_script_passes_and_its_check_stops_at_the_cap() {
    for (tenths, bars) in [(0, 500), (1, 500), (2, 63), (5, 32), (20, 10), (80, 7)] {
        assert_eq!(saved(&format!("{tenths} -")), Ok(bars), "{tenths} tenths");
    }
}

/// A throw the pass reaches is refused with its line, inside a call of many
/// bars or on a slow script's single one. A throw on the bar after the last it
/// reaches passes.
#[test]
fn a_throw_inside_the_cap_is_refused_with_its_line() {
    let thrown = Err(("JS_THROWN".to_owned(), Some(1)));
    for source in ["0 0", "0 499", "1 40", "5 43", "80 6"] {
        assert_eq!(saved(source), thrown, "{source}");
    }
    assert_eq!(saved("5 44"), Ok(32));
    assert_eq!(saved("80 7"), Ok(7));
}

/// A bar that needs more than its own fuel ends the check and passes: a chart
/// gives a call of many bars all their fuel, so it may run there.
#[test]
fn a_bar_over_its_own_fuel_ends_the_check_and_passes() {
    assert_eq!(saved("170 -"), Ok(0));
}

/// What a save lets through, the asked-for check still finds: it runs every
/// bar, however slow the script.
#[test]
fn the_asked_for_check_still_runs_every_bar_of_a_slow_script() {
    let asked = |source: &str| {
        check(DraftInput {
            id: "slow.js",
            source,
            placement: ScriptPlacement::<u64>::Anywhere,
            history: &history(),
            runtime: Some(&Priced),
            repeat: RepeatPolicy::OncePerBar,
        })
    };
    assert_eq!(asked("80 -").expect("passes").bars, 500);
    let faults = asked("80 499").expect_err("the last bar throws");
    assert_eq!(faults[0].line, Some(1));
}
