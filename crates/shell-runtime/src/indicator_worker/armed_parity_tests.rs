//! An armed script against the same script on the chart: `cvd` and the
//! carried `ta.*` values read the same on every bar.

use quantick_engine::{Bar, Side};
use quantick_indicators::javascript::JsIndicator;
use quantick_indicators::{Indicator, IndicatorBar, PlotId};
use quantick_session::script_draft::{self, DraftInput, HistoricalClose};
use quantick_session::script_strategies::{ArmSpec, RepeatPolicy, ScriptArm, ScriptPlacement};
use quantick_session::strategies::{LiveClose, Print, TabStrategies};
use quantick_strategy::runner::StrategyPort;
use quantick_trading::{Command, VenueEvent};
use rust_decimal::Decimal;

use crate::scripts::script_runtime;

/// Plots each carried value and rings with all of them, so the armed run's
/// numbers can be read back.
const SOURCE: &str = r#"
indicator("Carried");
const [line] = ta.macd(close, 12, 26, 9);
const values = [cvd[0], ta.ema(close, 200), ta.rsi(close, 14), ta.atr(14), line];
values.forEach((value, i) => plot(value, "v" + i));
alert(values.join(" "), { side: "buy" });
"#;

/// Past the 500-bar window, so a run that started late would differ.
const BARS: i64 = 900;
const ARMED_AFTER: usize = 700;
const PANE: u64 = 1;

struct Flat;

impl StrategyPort for Flat {
    fn apply(&mut self, _command: Command) -> Vec<VenueEvent> {
        Vec::new()
    }

    fn is_flat(&self) -> bool {
        true
    }
}

fn fixture() -> Vec<Bar> {
    (0..BARS)
        .map(|i| {
            let open = Decimal::from(100) + Decimal::from(i * 7 % 31);
            let close = Decimal::from(100) + Decimal::from((i + 1) * 7 % 31);
            Bar {
                open_time: i * 1_000,
                close_time: i * 1_000 + 999,
                open,
                high: open.max(close) + Decimal::ONE,
                low: open.min(close) - Decimal::ONE,
                close,
                buy_volume: Decimal::from(1 + i % 5),
                sell_volume: Decimal::TWO,
                trade_count: 2,
            }
        })
        .collect()
}

fn chart_run(bars: &[Bar]) -> JsIndicator {
    let bars: Vec<IndicatorBar> = bars.iter().map(IndicatorBar::from).collect();
    let mut chart = JsIndicator::load(script_runtime(), SOURCE).expect("loads");
    chart.on_close_many(&bars, 0, &[]).expect("runs");
    chart
}

/// Publish the script on a chart holding `bars[..loaded]`, through the door
/// an armed draft goes, then sweep the rest live and compare each ring with
/// the chart's row.
fn armed_matches_the_chart_from(loaded: usize) {
    let bars = fixture();
    let chart = chart_run(&bars);
    let close = |(slot, bar): (usize, &Bar)| LiveClose {
        bar: bar.clone(),
        poc: None,
        slot,
    };
    let history: Vec<HistoricalClose> = (bars[..loaded].iter().enumerate())
        .map(|at| HistoricalClose {
            close: close(at),
            region: None,
        })
        .collect();
    let prepared = script_draft::prepare(DraftInput::<u64> {
        id: "carried.js",
        source: SOURCE,
        placement: ScriptPlacement::Anywhere,
        history: &history,
        runtime: Some(script_runtime()),
        repeat: RepeatPolicy::OncePerBar,
    })
    .unwrap_or_else(|errors| panic!("{}", errors[0].message));
    let mut tab = TabStrategies::<u64>::default();
    script_draft::commit(&mut tab, PANE, prepared);

    for (at, bar) in bars.iter().enumerate().skip(loaded) {
        tab.queue_closed(PANE, bar, None, at, true);
        let print = Print {
            events: &[],
            now_ms: 0,
        };
        let rings = tab
            .evaluate(
                &[PANE],
                &mut Flat,
                print,
                |_, _| true,
                |_, _, _| None,
                |_| None,
            )
            .rings;
        let (_, ring) = rings.first().expect("the script rings on every bar");
        let got: Vec<f64> = (ring.alert.title.split(' '))
            .map(|text| text.parse().expect("a number"))
            .collect();
        assert_eq!(got.len(), 5);
        for (plot, got) in got.iter().enumerate() {
            let shown = chart.plots().column(PlotId::new(plot))[at];
            assert!(
                got.to_bits() == shown.to_bits() || (got.is_nan() && shown.is_nan()),
                "bar {at}, value {plot}: armed {got}, chart {shown}"
            );
        }
    }
}

#[test]
fn an_armed_script_reads_the_charts_values_from_the_first_bar() {
    armed_matches_the_chart_from(0);
}

#[test]
fn a_script_armed_on_a_long_chart_carries_on_from_its_first_bar() {
    armed_matches_the_chart_from(ARMED_AFTER);
}

/// Evaluate `tab`'s pane over whatever it has queued; the rings.
fn evaluate(tab: &mut TabStrategies<u64>) -> Vec<(u64, quantick_indicators::ScriptAlarm)> {
    let print = Print {
        events: &[],
        now_ms: 0,
    };
    tab.evaluate(
        &[PANE],
        &mut Flat,
        print,
        |_, _| true,
        |_, _, _| None,
        |_| None,
    )
    .rings
}

/// Armed through the call on a long chart, its warm-up runs on its own
/// thread; a bar that closes right after the arm runs once, judged or kept
/// for after the warm-up; from then on every ring reads the chart's values.
#[test]
fn a_script_armed_through_the_call_warms_off_the_frame_and_carries_on() {
    let bars = fixture();
    let chart = chart_run(&bars);
    let mut tab = TabStrategies::<u64>::default();
    let history: Vec<_> = (bars[..ARMED_AFTER].iter())
        .map(|bar| (bar.clone(), None))
        .collect();
    let reading = tab
        .arm_script(
            ScriptArm {
                pane_id: PANE,
                script: "carried.js",
                source: SOURCE,
                runtime: Some(script_runtime()),
                spec: ArmSpec::alarm(Side::Buy),
            },
            || history,
        )
        .expect("arms");
    assert_eq!(reading.disarm_reason, None);

    tab.queue_closed(PANE, &bars[ARMED_AFTER], None, ARMED_AFTER, true);
    let _ = evaluate(&mut tab);
    let waited = std::time::Instant::now();
    while tab.script_readings()[0].warming_up {
        assert!(waited.elapsed().as_secs() < 30, "the warm-up finishes");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let _ = evaluate(&mut tab);
    }
    assert_eq!(tab.script_readings()[0].disarm_reason, None);

    for (at, bar) in bars.iter().enumerate().skip(ARMED_AFTER + 1) {
        tab.queue_closed(PANE, bar, None, at, true);
        let rings = evaluate(&mut tab);
        let (_, ring) = rings.first().expect("the script rings on every bar");
        let got: Vec<f64> = (ring.alert.title.split(' '))
            .map(|text| text.parse().expect("a number"))
            .collect();
        for (plot, got) in got.iter().enumerate() {
            let shown = chart.plots().column(PlotId::new(plot))[at];
            assert!(
                got.to_bits() == shown.to_bits() || (got.is_nan() && shown.is_nan()),
                "bar {at}, value {plot}: armed {got}, chart {shown}"
            );
        }
    }
}
