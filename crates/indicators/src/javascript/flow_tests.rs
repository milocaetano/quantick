#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::sync::Mutex;

use quantick_engine::{Bar, DEFAULT_LEVEL_CAP, FootprintBuilder, Side, Trade};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::{BATCH_BARS, JsScript};
use crate::bar::IndicatorBar;
use crate::footprint_bar::FootprintBar;
use crate::script_flow::{
    BarFlow, Footprint, FootprintMissing, KINDS, MAX_CALL_BYTES, MAX_FOOTPRINT_ROWS, bar_json,
    json_bytes, kind_names,
};
use crate::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};

/// An engine that declares `data` as its source's first line names it and
/// records what every run call carried.
struct Recording;

static RECORDING: Recording = Recording;
static CALLS: Mutex<Vec<Value>> = Mutex::new(Vec::new());

struct Loaded(Value);

impl ScriptRuntime for Recording {
    fn load(&self, source: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        let data = if source.contains("data: [\"footprint\"]") {
            json!(["footprint"])
        } else {
            Value::Null
        };
        Ok(Box::new(Loaded(data)))
    }
}

/// The declaring run learns every registered kind, each at its globals for a
/// bar with no data; the ones scripts already read are spelled out.
fn assert_learns_every_kind(data: &Value) {
    let data = data.as_object().expect("the kinds by name");
    let told: BTreeSet<&str> = data.keys().map(String::as_str).collect();
    let registered: BTreeSet<&str> = kind_names().collect();
    assert_eq!(told, registered);
    for kind in KINDS {
        let no_data = bar_json(&[kind], &BarFlow::default());
        assert_eq!(data[kind.name], no_data, "{}", kind.name);
    }
    let published = [
        (
            "footprint",
            json!({ "footprint": null, "footprintMissing": "not_given" }),
        ),
        (
            "prints",
            json!({ "prints": null, "printsMissing": "not_given", "gap": null }),
        ),
        (
            "book",
            json!({ "book": {
                "state": "pending", "final": false, "observedAt": null, "heldMs": null,
                "precision": null, "open": null, "close": null, "drops": null, "gaps": [],
                "levelsTruncated": false, "dropsTruncated": false, "events": null, "eventsMissing": "not_named",
            } }),
        ),
    ];
    for (name, globals) in published {
        assert_eq!(data[name], globals, "{name}");
    }
}

impl Script for Loaded {
    fn call(&mut self, hook: &str, input: &Value, _: u64) -> Result<Value, ScriptFault> {
        if hook == super::DECLARE {
            assert_learns_every_kind(&input["data"]);
            return Ok(json!({
                "declared": { "kind": "indicator", "title": "probe", "overlay": false, "data": self.0 },
                "inputs": [],
                "plots": [],
            }));
        }
        CALLS.lock().unwrap().push(input.clone());
        let results: Vec<Value> = (input["bars"].as_array().unwrap().iter())
            .map(|_| json!([[], [], null]))
            .collect();
        Ok(json!({ "state": "{}", "results": results }))
    }
}

/// A bar whose ladder holds `rows` rows of long numbers.
fn heavy(index: i64, rows: usize) -> IndicatorBar {
    let trades: Vec<Trade> = (0..rows)
        .map(|row| Trade {
            agg_id: row as u64,
            timestamp_ms: index,
            price: Decimal::new(123_456_789_012, 6) + Decimal::from(row),
            quantity: Decimal::new(1_234_567_891, 9),
            side: if row % 2 == 0 { Side::Buy } else { Side::Sell },
        })
        .collect();
    let mut ladders = FootprintBuilder::new(Decimal::ONE, DEFAULT_LEVEL_CAP);
    let mut bar = Bar::opened_by(&trades[0]);
    for trade in &trades {
        ladders.push(trade);
        bar.extend(trade);
    }
    IndicatorBar::from(&FootprintBar::new(bar, ladders.close().as_ref()))
}

/// The run calls `body` made, taken from the shared record.
fn calls(body: impl FnOnce()) -> Vec<Value> {
    // The record is shared by every test in this file.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap();
    CALLS.lock().unwrap().clear();
    body();
    std::mem::take(&mut *CALLS.lock().unwrap())
}

#[test]
fn the_declaration_reads_the_named_data() {
    let script = JsScript::load(
        &RECORDING,
        "indicator(\"probe\", { data: [\"footprint\"] });",
    )
    .expect("loads");
    assert_eq!(script.declaration().data, vec!["footprint"]);
    let plain = JsScript::load(&RECORDING, "indicator(\"probe\");").expect("loads");
    assert!(plain.declaration().data.is_empty());
}

#[test]
fn a_script_that_names_no_data_is_sent_none() {
    let bars: Vec<IndicatorBar> = (0..3).map(|i| heavy(i, 4)).collect();
    let made = calls(|| {
        let mut script = JsScript::load(&RECORDING, "indicator(\"probe\");").expect("loads");
        script.run(&bars, &Value::Null, |_| {}).expect("runs");
    });
    assert_eq!(made.len(), 1);
    assert!(made[0].get("flow").is_none(), "no data was named");
}

#[test]
fn heavy_ladders_mean_fewer_bars_per_call_and_every_bar_still_arrives() {
    let bars: Vec<IndicatorBar> = (0..BATCH_BARS as i64)
        .map(|i| heavy(i, MAX_FOOTPRINT_ROWS))
        .collect();
    let made = calls(|| {
        let mut script = JsScript::load(
            &RECORDING,
            "indicator(\"probe\", { data: [\"footprint\"] });",
        )
        .expect("loads");
        let mut outputs = 0;
        script
            .run(&bars, &Value::Null, |_| outputs += 1)
            .expect("runs");
        assert_eq!(outputs, bars.len());
    });
    assert!(made.len() > 1, "one call would carry more than the cap");
    let mut sent = 0;
    for call in &made {
        let flow = call["flow"].as_array().expect("each call carries the data");
        assert_eq!(flow.len(), call["bars"].as_array().unwrap().len());
        assert!(json_bytes(&call["flow"]) <= MAX_CALL_BYTES + 2 * flow.len());
        for globals in flow {
            assert_eq!(
                globals["footprint"]["price"].as_array().unwrap().len(),
                MAX_FOOTPRINT_ROWS,
                "no row is cut"
            );
        }
        sent += flow.len();
    }
    assert_eq!(sent, bars.len());
}

#[test]
fn a_preview_reads_the_forming_bars_data() {
    let mut forming = heavy(9, 2);
    forming.flow.footprint = Footprint::Missing(FootprintMissing::Approximated);
    let made = calls(|| {
        let mut script = JsScript::load(
            &RECORDING,
            "indicator(\"probe\", { data: [\"footprint\"] });",
        )
        .expect("loads");
        script.preview(&forming).expect("previews");
    });
    assert_eq!(
        made[0]["flow"],
        json!([{ "footprint": null, "footprintMissing": "approximated" }])
    );
}
