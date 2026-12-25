//! `data: ["prints"]` end to end: engine trades cut into bars by the chart,
//! each bar's own prints and the tab's feed gaps, the host, a script on the
//! real engine reading them.
//!
//! The committed `poc` trade fixture in tick(3) bars, a silence inside its
//! third bar; the limit's `truncated` and `total`; and the labelled `null`
//! where a bar has no prints to give.

use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::state::{BarSpec, ChartState, SpecSelector};
use quantick_engine::test_support::flat_bar;
use quantick_engine::{Side, Trade, fixture};
use quantick_indicators::javascript::{JsIndicator, JsScript};
use quantick_indicators::script_flow::MAX_PRINTS;
use quantick_indicators::{FootprintBar, Indicator, IndicatorBar, IndicatorHost, golden};
use rust_decimal::Decimal;

const TRADES: &str = include_str!("../../tests/fixtures/poc/trades.csv");

/// Plots what it reads of the prints. `gap` is -1 for `null`; `missing` is
/// 1 for `candle` and 2 for `not_given`.
const SCRIPT: &str = r#"indicator("prints probe", { data: ["prints"] });
const p = prints;
const sum = (values) => values.reduce((total, value) => total + value, 0);
plot(p === null ? NaN : p.time.length, "kept");
plot(p === null ? NaN : p.total, "total");
plot(p === null ? NaN : (p.truncated ? 1 : 0), "truncated");
plot(p === null ? NaN : sum(p.size), "size");
plot(p === null ? NaN : p.side.filter((side) => side === "buy").length, "buys");
plot(p === null ? NaN : p.time[0] - time[0], "first print at open");
plot(gap === null ? -1 : (gap ? 1 : 0), "gap");
plot(["candle", "not_given"].indexOf(printsMissing) + 1, "missing");
"#;

fn script() -> JsIndicator {
    JsIndicator::load(crate::scripts::script_runtime(), SCRIPT).expect("the probe loads")
}

/// The fixture in tick(3) bars after one venue candle, with a silence the
/// feed marked inside the third bar, and the forming bar.
fn bars() -> (Vec<FootprintBar>, FootprintBar) {
    let trades: Vec<Trade> = fixture::parse_trades(TRADES).expect("the fixture parses");
    let mut state = ChartState::new(BarSpec::Tick(3));
    state.print_ranges_mut().want(true);
    trades.iter().for_each(|trade| state.ingest_live(trade));
    state
        .print_ranges_mut()
        .note_gaps(&[(1_700_000_000_650, 1_700_000_000_690)], None);
    let spec = SpecSelector::new(BarSpec::Tick(3));
    let prefix = [flat_bar(1_699_999_940_000, 1_699_999_999_999)];
    let series = PaneSeriesRead {
        history_prefix: &prefix,
        state: &state,
        spec: &spec,
    };
    let forming = series
        .partial_footprint_bar()
        .expect("two prints stay forming");
    (series.closed_footprint_bars(), forming)
}

fn rows(probe: &JsIndicator) -> Vec<String> {
    let csv = golden::plot_csv(probe);
    csv.lines().skip(1).map(str::to_owned).collect()
}

#[test]
fn each_bar_reads_its_own_prints_and_the_gap_bar_reads_true() {
    let (closed, _) = bars();
    let projected: Vec<IndicatorBar> = closed.iter().map(IndicatorBar::from).collect();
    let mut probe = script();
    golden::run_indicator(&mut probe, &projected).expect("the probe never fails");
    assert_eq!(
        rows(&probe),
        [
            // The venue candle: no prints of its own, an unknown timeline.
            "0,NaN,NaN,NaN,NaN,NaN,NaN,-1.0,1.0",
            "1,3.0,3.0,0.0,3.5,2.0,0.0,0.0,0.0",
            "2,3.0,3.0,0.0,2.5,2.0,0.0,0.0,0.0",
            // The silence fell inside this bar.
            "3,3.0,3.0,0.0,5.0,2.0,0.0,1.0,0.0",
        ]
    );
}

#[test]
fn a_preview_reads_the_forming_bars_prints() {
    let (closed, forming) = bars();
    let mut host = IndicatorHost::new();
    let id = host.add(Box::new(script()));
    for bar in &closed {
        host.push_closed_bar(bar);
    }
    host.set_partial(Some(&forming));
    assert!(host.error(id).is_none(), "{:?}", host.error(id));
    let frame = host.preview(id).expect("a forming bar is previewed");
    // 103.0 bought 2.0, 102.5 sold 0.5.
    assert_eq!(frame.values, vec![2.0, 2.0, 0.0, 2.5, 1.0, 0.0, 0.0, 0.0]);
}

/// The steps a preview walks through the forming bar are bare engine bars.
#[test]
fn a_preview_step_reads_not_given_and_an_unknown_gap() {
    let (closed, forming) = bars();
    let mut host = IndicatorHost::new();
    let id = host.add(Box::new(script()));
    for bar in &closed {
        host.push_closed_bar(bar);
    }
    let mut read = Vec::new();
    host.walk_partial_prefixes(std::slice::from_ref(&forming.bar), |_, previews| {
        let frame = previews.get(id).expect("the step is previewed");
        read.push((frame.values[0].is_nan(), frame.values[6], frame.values[7]));
    });
    assert_eq!(read, vec![(true, -1.0, 2.0)]);
}

#[test]
fn past_the_limit_the_first_prints_arrive_and_total_counts_every_one() {
    let count = MAX_PRINTS + 52;
    let mut state = ChartState::new(BarSpec::Tick(count as u64));
    state.print_ranges_mut().want(true);
    for id in 0..=count as u64 {
        state.ingest_live(&Trade {
            agg_id: id,
            timestamp_ms: 1_700_000_000_000 + id as i64,
            price: Decimal::from(100 + id % 3),
            quantity: Decimal::ONE,
            side: if id % 2 == 0 { Side::Buy } else { Side::Sell },
        });
    }
    let spec = SpecSelector::new(BarSpec::Tick(count as u64));
    let series = PaneSeriesRead {
        history_prefix: &[],
        state: &state,
        spec: &spec,
    };
    let bars = [IndicatorBar::from(&series.footprint_bar(0))];
    let mut probe = script();
    golden::run_indicator(&mut probe, &bars).expect("the probe never fails");
    assert_eq!(
        rows(&probe),
        [format!(
            "0,{MAX_PRINTS}.0,{count}.0,1.0,{MAX_PRINTS}.0,1024.0,0.0,0.0,0.0"
        )]
    );
}

#[test]
fn reading_prints_without_naming_them_stops_with_the_fix() {
    let error = JsScript::load(
        crate::scripts::script_runtime(),
        "indicator(\"forgot\");\nplot(gap ? 1 : 0, \"x\");\n",
    )
    .err()
    .expect("the declaring run reads gap");
    assert_eq!(error.code, "JS_THROWN");
    assert!(
        error.message.contains("data: [\"prints\"]"),
        "{}",
        error.message
    );
}

/// The host keeps past prints only while a script reads them: a script
/// added later reads them as not given, never as an empty bar, and a rebuild
/// gives them back.
#[test]
fn past_prints_are_kept_only_while_a_script_reads_them() {
    let (closed, _) = bars();
    let column = script().descriptor().plots[7].id;
    let missing = |host: &IndicatorHost, id| {
        let plots = host.plots(id).expect("hosted");
        plots.column(column).to_vec()
    };
    let mut host = IndicatorHost::new();
    let reader = host.add(Box::new(script()));
    for bar in &closed {
        host.push_closed_bar(bar);
    }
    let late = host.add(Box::new(script()));
    assert_eq!(
        missing(&host, late),
        missing(&host, reader),
        "kept for a reader"
    );

    let mut bare = IndicatorHost::new();
    for bar in &closed {
        bare.push_closed_bar(bar);
    }
    let late = bare.add(Box::new(script()));
    assert_eq!(
        missing(&bare, late),
        [1.0, 2.0, 2.0, 2.0],
        "not given, never empty"
    );
    bare.rebuild(&closed, None);
    assert_eq!(missing(&bare, late), [1.0, 0.0, 0.0, 0.0]);
}
