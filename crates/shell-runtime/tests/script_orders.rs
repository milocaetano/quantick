//! A script armed to place paper orders, on the real engine: which of its
//! calls enter, the distances an entry states, and the trader's own, which win
//! over them.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_engine::test_support::dec;
use quantick_engine::{Bar, Side};
use quantick_shell_runtime::scripts::script_runtime;
use quantick_strategy::runner::StrategyPort;
use quantick_strategy::script::{ArmSpec, ResolvedPlacement, Script, ScriptInstance};
use quantick_strategy::{OrderQuantity, SignalAction, SignalOrder};
use quantick_trading::{Bracket, Command, VenueEvent};
use rust_decimal::Decimal;

/// A flat account that keeps every command it is handed.
#[derive(Default)]
struct Account(Vec<Command>);

impl StrategyPort for Account {
    fn apply(&mut self, command: Command) -> Vec<VenueEvent> {
        self.0.push(command);
        Vec::new()
    }

    fn is_flat(&self) -> bool {
        true
    }
}

/// One bar from 100.1 to 101.4, its low 99.9 and its high 101.5.
fn bar() -> Bar {
    Bar {
        open_time: 1_700_000_000_000,
        close_time: 1_700_000_000_999,
        open: dec("100.1"),
        high: dec("101.5"),
        low: dec("99.9"),
        close: dec("101.4"),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

fn open(source: &str) -> Script {
    Script::open("t.js", source, Some(script_runtime())).expect("it arms")
}

/// One contract bought on a signal, with the trader's `stop` and `gain`.
fn order_spec(stop: &str, gain: &str) -> ArmSpec<()> {
    ArmSpec {
        action: SignalAction::Order(SignalOrder {
            quantity: OrderQuantity::Fixed(Decimal::ONE),
            stop: dec(stop),
            gain: dec(gain),
        }),
        ..ArmSpec::alarm(Side::Buy)
    }
}

/// The orders a `strategy()` whose entry says `options` places on [`bar`],
/// armed with the trader's `stop` and `gain`, and the badge line after it.
fn orders(options: &str, stop: &str, gain: &str) -> (Vec<Command>, String) {
    let source = format!(
        "strategy('t'); if (close[0] > open[0]) strategy.entry('buy', {{ message: 'up'{options} }});"
    );
    let script = open(&source);
    let spec = order_spec(stop, gain);
    let mut instance: ScriptInstance<()> = ScriptInstance::arm(1, &script, spec, Vec::new());
    let mut account = Account::default();
    let anywhere = (ResolvedPlacement::Anywhere, true);
    instance.on_closed_bar(&bar(), None, Some(&anywhere), &mut account, 0);
    assert_eq!(instance.fault(), None, "{options}");
    (account.0, instance.armed().status_line())
}

fn market(stop: Option<&str>, gain: Option<&str>) -> Vec<Command> {
    vec![Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ONE,
        bracket: Bracket::whole(stop.map(dec), gain.map(dec)),
    }]
}

#[test]
fn an_entry_states_its_distances_and_the_traders_win() {
    // Float noise of `high - low` is gone at 8 places: 101.5 - 99.9 is 1.6.
    let both = ", stop: 2 * (high[0] - low[0]), gain: high[0] - low[0]";
    let cases = [
        (
            "stated, from the close",
            both,
            "0",
            "0",
            Some("98.2"),
            Some("103"),
        ),
        (
            "one stated leg",
            ", stop: 1.5",
            "0",
            "0",
            Some("99.9"),
            None,
        ),
        ("none stated", "", "0", "0", None, None),
        (
            "the trader's both",
            both,
            "3",
            "4",
            Some("98.4"),
            Some("105.4"),
        ),
        (
            "the trader's one drops the entry's",
            both,
            "3",
            "0",
            Some("98.4"),
            None,
        ),
    ];
    for (case, options, stop, gain, sl, tp) in cases {
        assert_eq!(orders(options, stop, gain).0, market(sl, tp), "{case}");
    }
}

#[test]
fn a_distance_that_is_not_above_zero_places_no_order() {
    let (placed, _) = orders(", stop: state.unset, gain: state.unset", "0", "0");
    assert_eq!(placed, Vec::new(), "both legs written and undefined");
    for stated in ["-1", "0", "NaN", "Infinity", "1e-9", "1e13", "undefined"] {
        let (placed, line) = orders(&format!(", stop: 1, gain: {stated}"), "0", "0");
        assert_eq!(placed, Vec::new(), "{stated}");
        assert!(line.contains("not a distance"), "{stated}: {line}");
        // The trader's own distances do not depend on the script's.
        let (placed, _) = orders(&format!(", gain: {stated}"), "3", "4");
        assert_eq!(placed, market(Some("98.4"), Some("105.4")), "{stated}");
    }
}

/// The orders `body` of a `strategy()` places on [`bar`], and whether it rang.
fn entered(body: &str) -> (Vec<Command>, bool, ScriptInstance<()>) {
    let script = open(&format!("strategy('t'); {body}"));
    let spec = order_spec("0", "0");
    let mut instance: ScriptInstance<()> = ScriptInstance::arm(1, &script, spec, Vec::new());
    let mut account = Account::default();
    let anywhere = (ResolvedPlacement::Anywhere, true);
    let rang = instance.on_closed_bar(&bar(), None, Some(&anywhere), &mut account, 0);
    (account.0, rang.is_some(), instance)
}

#[test]
fn a_script_that_names_the_entry_call_enters_by_it_alone() {
    let order = market(None, None);
    let cases = [
        (
            "an alert alone, the older form",
            "alert('up', { side: 'buy' });",
            order.clone(),
        ),
        (
            "a name in a comment or a string only",
            "// strategy.entry\n alert('strategy.entry(', { side: 'buy' });",
            order.clone(),
        ),
        (
            "an alert beside a call that did not run",
            "alert('up', { side: 'buy' }); if (close[0] < 0) strategy.entry('buy');",
            Vec::new(),
        ),
        (
            "an alert before the entry",
            "alert('up', { side: 'buy' }); strategy.entry('buy');",
            order,
        ),
    ];
    for (case, body, expected) in cases {
        let (placed, rang, _) = entered(body);
        assert!(rang, "{case}: the signal rings");
        assert_eq!(placed, expected, "{case}");
    }
}

#[test]
fn an_indicator_has_no_entry_and_a_hidden_call_is_a_fault() {
    let refused = Script::open(
        "t.js",
        "indicator('t'); if (close[0] > 0) strategy.entry('buy');",
        Some(script_runtime()),
    );
    let refusal = refused.expect_err("an indicator only rings").to_string();
    assert!(refusal.contains("belongs to strategy()"), "{refusal}");

    let (placed, _, instance) = entered("if (close[0] > 0) strategy['ent' + 'ry']('buy');");
    assert_eq!(placed, Vec::new());
    let fault = instance.fault().expect("refused").to_string();
    assert!(
        fault.contains("write the call as strategy.entry"),
        "{fault}"
    );
}
