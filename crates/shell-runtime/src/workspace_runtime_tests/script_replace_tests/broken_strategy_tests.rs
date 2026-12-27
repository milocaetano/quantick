//! A strategy whose file is broken while it runs: the chart stops it and keeps
//! its input values by name. One armed on the simulator runs the copy it was
//! armed with, so neither its state nor its orders change.

use super::*;
use quantick_engine::{Side, Trade};
use quantick_paper::account::PaperAccount;
use quantick_session::script_strategies::{ArmSpec, OrderQuantity, ScriptArm};
use quantick_session::script_strategies::{SignalAction, SignalOrder};
use quantick_trading::OrderIntent;
use rust_decimal::Decimal;

/// Buys on every bar that closes up.
const BUYS: &str = "strategy(\"buys\");
if (close[0] > open[0]) alert(\"up\", { side: \"buy\" });
plot(close[0], \"p\");
";
const THROWS: &str = "strategy(\"buys\");\nif (close[0] > 0) throw new Error('later');\n";
/// The desk with [`BUYS`] on its charts and armed on its flow chart, sending
/// simulator orders with a stop and a target 20 away.
pub(super) struct Armed {
    pub(super) desk: Desk,
    prints: u64,
}

impl Armed {
    pub(super) fn new() -> Self {
        let mut desk = desk_running();
        save(&mut desk, BUYS);
        let tab = desk.runtime.tabs.runtime_mut(0);
        let pane_id = tab.flow_pane.id;
        let request = ScriptArm {
            pane_id,
            script: "line.js",
            source: BUYS,
            runtime: Some(crate::scripts::script_runtime()),
            spec: ArmSpec {
                action: SignalAction::Order(SignalOrder {
                    quantity: OrderQuantity::Fixed(Decimal::ONE),
                    stop: Decimal::from(20),
                    gain: Decimal::from(20),
                }),
                ..ArmSpec::alarm(Side::Buy)
            },
        };
        (tab.core.market.strategies)
            .arm_script(request, Vec::new)
            .expect("arms");
        let mut armed = Self { desk, prints: 0 };
        while armed.stands().contains("warming_up: true") {
            std::thread::yield_now();
        }
        armed
    }

    /// The next print of a tape that only rises, five points a flow bar.
    pub(super) fn print(&mut self) {
        self.prints += 1;
        let price = 31 + self.prints as i64 / 10;
        let trade = Trade {
            agg_id: 1_000 + self.prints,
            timestamp_ms: 3_600_000 + self.prints as i64 * 100,
            price: Decimal::from(price),
            quantity: Decimal::ONE,
            side: Side::Buy,
        };
        let tab = self.desk.runtime.tabs.runtime_mut(0);
        tab.ingest_live_trade_at(&trade, trade.timestamp_ms);
    }

    /// Everything the trader could see of the armed strategy: how it stands,
    /// the rings it raised, the position, the orders and the closed trades.
    pub(super) fn stands(&mut self) -> String {
        let tab = self.desk.runtime.tabs.runtime_mut(0);
        tab.core.market.strategies.catch_up_scripts();
        let readings = tab.core.market.strategies.script_readings();
        let rings = tab.core.market.drain_rings().count();
        let account = &tab.paper;
        format!(
            "{readings:?}\n{rings} rings\n{:?}\n{:?}\n{:?}",
            account.position_summary(),
            account.working_orders(),
            account.session_trades(),
        )
    }

    pub(super) fn paper(&mut self) -> &mut PaperAccount {
        self.desk.runtime.tabs.runtime_mut(0).paper.account_mut()
    }
}

/// Side by side with a twin whose file nobody touches: flat, with a limit
/// resting, with its entry sent and with a position open under its stop and
/// target. Both go on alike, while the chart says the file is broken.
#[test]
fn an_armed_strategy_does_not_follow_a_file_saved_broken() {
    // The first flow bar already holds one print of the history.
    for (when, prints) in [
        ("flat", 10),
        ("limit resting", 10),
        ("waiting for fill", 49),
        ("in position", 60),
    ] {
        for broken in ["strategy(\"buys\");\nplot(;\n", THROWS] {
            let case = format!("{when}, {broken}");
            let (mut armed, mut twin) = (Armed::new(), Armed::new());
            for side in [&mut armed, &mut twin] {
                (0..prints).for_each(|_| side.print());
                if when == "limit resting" {
                    let limit = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::TEN);
                    side.paper().venue_mut().submit(limit);
                    assert_eq!(side.paper().working_orders().len(), 1);
                } else if when != "flat" {
                    assert!(side.stands().contains(when), "{case}");
                }
            }

            let path = armed.desk.dir.join("indicators").join("line.js");
            write_outside(&path, broken);
            watch(&mut armed.desk);
            assert_eq!(armed.stands(), twin.stands(), "{case}");
            for print in 0..500 {
                armed.print();
                twin.print();
                assert_eq!(armed.stands(), twin.stands(), "{case}, print {print}");
            }
            // A resting order holds a strategy's next entry back.
            let went_on = if when == "limit resting" {
                armed.paper().working_orders().len() == 1
            } else {
                armed.paper().session_trades().len() >= 2
            };
            assert!(went_on, "{case}");
            let shown = view(&mut armed.desk, 0, FLOW);
            assert!(shown.error.is_some(), "{case}: the chart says it stopped");
        }
    }
}

/// Mended in the app with its inputs in another order, the values the trader
/// set still go to theirs, also those set while no chart ran it.
#[test]
fn a_strategy_broken_outside_and_mended_keeps_its_inputs_by_name() {
    let strategy = |source: &str| source.replace("indicator(", "strategy(");
    let mut desk = desk_running();
    save(&mut desk, &strategy(FIRST));
    commit_on(&mut desk, FLOW, &[7, 3]);
    let path = desk.dir.join("indicators").join("line.js");
    for broken in ["strategy(;", "strategy(\"half"] {
        write_outside(&path, broken);
        watch(&mut desk);
        for side in [FLOW, CONTEXT] {
            assert!(view(&mut desk, 0, side).error.is_some());
        }
    }
    // The settings form opens on what the chart shows.
    for (input, value) in [(0, 9), (1, 4)] {
        let shown = view(&mut desk, 0, FLOW);
        let mut values = shown.input_values.clone();
        assert_eq!(shown.descriptor.inputs.len(), values.len());
        values[input] = InputValue::Int(value);
        let values: Vec<i64> = (values.iter())
            .map(|value| match value {
                InputValue::Int(value) => *value,
                other => panic!("{other:?}"),
            })
            .collect();
        commit_on(&mut desk, FLOW, &values);
        for side in [FLOW, CONTEXT] {
            assert!(view(&mut desk, 0, side).error.is_some());
        }
    }
    save(&mut desk, &strategy(REORDERED));
    assert_eq!(drawn(&mut desk, FLOW), [1049.0, 1089.0, 1129.0]);
    assert_eq!(reopened(&mut desk), [4, 1000, 9].map(InputValue::Int));
}
