//! `data: ["footprint"]` end to end: engine trades, the engine's ladder per
//! bar, the host, a script on the real engine reading the rows.
//!
//! Golden over the committed `poc` trade fixture for the closed bars, the
//! forming bar's rows in a preview, and the labelled `null` when a bar has
//! no ladder or only an approximated one.

use quantick_engine::{
    BarBuilder, DEFAULT_LEVEL_CAP, FootprintBuilder, TickBarBuilder, Trade, fixture,
};
use quantick_indicators::javascript::{BATCH_BARS, JsIndicator, JsScript};
use quantick_indicators::script_flow::{MAX_FOOTPRINT_ROWS, kind_names};
use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use quantick_indicators::{FootprintBar, Indicator, IndicatorBar, IndicatorHost, golden};
use rust_decimal::Decimal;

const TRADES: &str = include_str!("../../tests/fixtures/poc/trades.csv");
const EXPECTED: &str = include_str!("../../tests/fixtures/footprint_data/golden.csv");

/// Plots what it reads of the ladder; `missing` is 1 for `no_ladder`, 2
/// for `approximated` and 3 for `not_given`.
const SCRIPT: &str = r#"indicator("footprint probe", { data: ["footprint"] });
const fp = footprint;
const sum = (values) => values.reduce((total, value) => total + value, 0);
plot(fp === null ? NaN : fp.price.length, "rows");
plot(fp === null ? NaN : fp.price[0], "low row");
plot(fp === null ? NaN : sum(fp.buy), "buy");
plot(fp === null ? NaN : sum(fp.sell), "sell");
plot(fp === null ? NaN : sum(fp.trades), "trades");
plot(fp === null ? NaN : fp.row, "row");
plot(fp === null ? NaN : (fp.aggregated ? 1 : 0), "aggregated");
const why = ["no_ladder", "approximated", "not_given"].indexOf(footprintMissing) + 1;
plot(why, "missing");
"#;

fn script() -> JsIndicator {
    JsIndicator::load(crate::scripts::script_runtime(), SCRIPT).expect("the probe loads")
}

/// Tick(3) bars of the fixture, each with its 0.5 ladder, and the forming one.
fn footprint_bars() -> (Vec<FootprintBar>, FootprintBar) {
    let trades: Vec<Trade> = fixture::parse_trades(TRADES).expect("the fixture parses");
    let mut bars = TickBarBuilder::new(3);
    let mut ladders = FootprintBuilder::new(Decimal::new(5, 1), DEFAULT_LEVEL_CAP);
    let mut closed = Vec::new();
    for trade in &trades {
        ladders.push(trade);
        if let Some(bar) = bars.push(trade) {
            closed.push(FootprintBar::new(bar, ladders.close().as_ref()));
        }
    }
    let forming = bars.partial().cloned().expect("two prints stay forming");
    (closed, FootprintBar::new(forming, ladders.partial()))
}

#[test]
fn the_fixture_rows_match_the_golden() {
    let (closed, _) = footprint_bars();
    let projected: Vec<IndicatorBar> = closed.iter().map(IndicatorBar::from).collect();
    let mut first = script();
    golden::run_indicator(&mut first, &projected).expect("the probe never fails");
    let mut second = script();
    golden::run_indicator(&mut second, &projected).expect("the probe never fails");
    let csv = golden::plot_csv(&first);
    assert_eq!(csv, golden::plot_csv(&second), "two runs must agree");
    assert_eq!(csv.replace("\r\n", "\n"), EXPECTED.replace("\r\n", "\n"));
}

#[test]
fn a_preview_reads_the_forming_bars_rows() {
    let (closed, forming) = footprint_bars();
    let mut host = IndicatorHost::new();
    let id = host.add(Box::new(script()));
    for bar in &closed {
        host.push_closed_bar(bar);
    }
    host.set_partial(Some(&forming));
    assert!(host.error(id).is_none(), "{:?}", host.error(id));
    let frame = host.preview(id).expect("a forming bar is previewed");
    // 102.5 sold 0.5, 103.0 bought 2.0.
    assert_eq!(frame.values, vec![2.0, 102.5, 2.0, 0.5, 2.0, 0.5, 0.0, 0.0]);
}

#[test]
fn a_script_added_later_reads_the_same_rows() {
    let (closed, _) = footprint_bars();
    let mut host = IndicatorHost::new();
    for bar in &closed {
        host.push_closed_bar(bar);
    }
    let id = host.add(Box::new(script()));
    let mut fresh = script();
    let projected: Vec<IndicatorBar> = closed.iter().map(IndicatorBar::from).collect();
    golden::run_indicator(&mut fresh, &projected).expect("the probe never fails");
    let hosted = host.plots(id).expect("hosted");
    for spec in &fresh.descriptor().plots {
        // Every bar has a ladder, so no column holds a NaN.
        assert_eq!(hosted.column(spec.id), fresh.plots().column(spec.id));
    }
}

#[test]
fn no_ladder_and_an_approximated_one_read_null_with_the_reason() {
    let (closed, _) = footprint_bars();
    let bars = [
        IndicatorBar::from(&FootprintBar::from(closed[0].bar.clone())),
        IndicatorBar::from(&FootprintBar::approximated(closed[1].bar.clone())),
    ];
    let mut probe = script();
    golden::run_indicator(&mut probe, &bars).expect("the probe never fails");
    let csv = golden::plot_csv(&probe);
    let rows: Vec<&str> = csv.lines().skip(1).collect();
    assert_eq!(
        rows,
        [
            "0,NaN,NaN,NaN,NaN,NaN,NaN,NaN,1.0",
            "1,NaN,NaN,NaN,NaN,NaN,NaN,NaN,2.0"
        ]
    );
}

/// The steps a preview walks through the forming bar are bare engine bars.
#[test]
fn a_preview_step_without_the_ladder_reads_not_given() {
    let (closed, forming) = footprint_bars();
    let mut host = IndicatorHost::new();
    let id = host.add(Box::new(script()));
    for bar in &closed {
        host.push_closed_bar(bar);
    }
    let mut missing = Vec::new();
    host.walk_partial_prefixes(std::slice::from_ref(&forming.bar), |_, previews| {
        let frame = previews.get(id).expect("the step is previewed");
        missing.push((frame.values[0].is_nan(), frame.values[7]));
    });
    assert_eq!(missing, vec![(true, 3.0)]);
}

#[test]
fn reading_footprint_without_naming_it_stops_with_the_fix() {
    let error = JsScript::load(
        crate::scripts::script_runtime(),
        "indicator(\"forgot\");\nplot(footprint === null ? 0 : 1, \"x\");\n",
    )
    .err()
    .expect("the declaring run reads footprint");
    assert_eq!(error.code, "JS_THROWN");
    assert!(
        error.message.contains("data: [\"footprint\"]"),
        "{}",
        error.message
    );
}

#[test]
fn an_unknown_data_kind_is_refused_with_the_known_ones() {
    let error = JsScript::load(
        crate::scripts::script_runtime(),
        "indicator(\"typo\", { data: [\"fotprint\"] });\n",
    )
    .err()
    .expect("an unknown kind is refused");
    let mut known: Vec<&str> = kind_names().collect();
    known.sort_unstable();
    assert!(
        error.message.contains(&format!("use {}", known.join(", "))),
        "{}",
        error.message
    );
}

#[test]
fn the_ladder_is_read_only() {
    let (closed, _) = footprint_bars();
    let bars = [IndicatorBar::from(&closed[0])];
    let source = "indicator(\"writes\", { data: [\"footprint\"] });\n\
                  if (footprint !== null) footprint.buy[0] = 99;\n";
    let mut script = JsScript::load(crate::scripts::script_runtime(), source).expect("loads");
    let (_, error) = script
        .run(&bars, &serde_json::Value::Null, |_| {})
        .expect_err("a frozen ladder cannot be written in strict mode");
    assert_eq!(error.code, "JS_THROWN");
}

/// The real engine, counting its loads: a call that faults is run again on
/// a fresh load, so one load means no call faulted.
struct Counted;

static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl ScriptRuntime for Counted {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        LOADS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        crate::scripts::script_runtime().load(source, limits)
    }
}

static COUNTED: Counted = Counted;

/// A bar whose ladder fills the row limit with short numbers: the most
/// values for the fewest bytes, the heaviest load on the script's heap.
fn full_ladder(index: i64) -> IndicatorBar {
    let prices: Vec<Trade> = (0..MAX_FOOTPRINT_ROWS as i64)
        .map(|row| Trade {
            agg_id: row as u64,
            timestamp_ms: index * 1_000 + row,
            price: Decimal::from(row),
            quantity: Decimal::ONE,
            side: quantick_engine::Side::Buy,
        })
        .collect();
    let mut ladders = FootprintBuilder::new(Decimal::ONE, DEFAULT_LEVEL_CAP);
    let mut bar = quantick_engine::Bar::opened_by(&prices[0]);
    for trade in &prices {
        ladders.push(trade);
        bar.extend(trade);
    }
    IndicatorBar::from(&FootprintBar::new(bar, ladders.close().as_ref()))
}

#[test]
fn a_full_batch_of_full_ladders_runs_without_a_fault() {
    let bars: Vec<IndicatorBar> = (0..BATCH_BARS as i64).map(full_ladder).collect();
    // The absorption sketch's per-bar work: a volume per row, sorted.
    let source = "indicator(\"heavy\", { data: [\"footprint\"] });\n\
                  const fp = footprint;\n\
                  const vol = fp === null ? [] : fp.price.map((_, i) => fp.buy[i] + fp.sell[i]);\n\
                  const sorted = [...vol].sort((a, b) => a - b);\n\
                  plot(sorted.length === 0 ? NaN : sorted[sorted.length >> 1], \"median\");\n";
    LOADS.store(0, std::sync::atomic::Ordering::SeqCst);
    let mut script = JsScript::load(&COUNTED, source).expect("loads");
    let mut medians = Vec::new();
    script
        .run(&bars, &serde_json::Value::Null, |output| {
            medians.push(output.plots[0])
        })
        .expect("runs");
    assert_eq!(medians, vec![1.0; BATCH_BARS]);
    assert_eq!(
        LOADS.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "no call faulted and was run again"
    );
}
