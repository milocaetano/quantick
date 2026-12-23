//! The built-in JavaScript library against the Pine it replaced: each twin
//! draws what `golden.txt` records for its Pine original, inputs, look and
//! values within rounding, and its recursive helpers carry their value from
//! the first bar, as Pine's do.

use quantick_indicators::golden::{
    bars_from_bars_csv, describe, diff_library_case, library_cases, plot_csv,
};
use quantick_indicators::javascript::JsIndicator;
use quantick_indicators::{Ctx, Indicator, IndicatorBar, PlotId};
use quantick_stores::script_library::EMBEDDED_SCRIPTS;

use crate::scripts::script_runtime;

const LIBRARY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../pine/tests/fixtures/library"
);

fn read(file: &str) -> String {
    std::fs::read_to_string(format!("{LIBRARY}/{file}")).expect("a library fixture")
}

fn source(script: &str) -> &'static str {
    let name = format!("{script}.js");
    (EMBEDDED_SCRIPTS.iter())
        .find(|(entry, _)| *entry == name)
        .unwrap_or_else(|| panic!("the catalog ships {name}"))
        .1
}

/// The cvd the host keeps: the running sum of each bar's delta.
fn cvd(bars: &[IndicatorBar]) -> Vec<f64> {
    (bars.iter())
        .scan(0.0, |sum, bar| {
            *sum += bar.delta();
            Some(*sum)
        })
        .collect()
}

#[test]
fn each_javascript_twin_draws_its_pine_golden() {
    let bars = bars_from_bars_csv(&read("bars.csv"));
    assert!(bars.len() > 500, "the run outgrows the 500-bar window");
    let cases = library_cases(&read("golden.txt"));
    let mut scripts: Vec<_> = cases.iter().map(|case| case.script.as_str()).collect();
    scripts.dedup();
    assert_eq!(scripts.len(), 10, "one twin per shipped built-in");
    for case in &cases {
        let base = JsIndicator::load(script_runtime(), source(&case.script))
            .unwrap_or_else(|error| panic!("{}: {error}", case.name));
        let values = case.bind(base.input_values());
        let mut indicator = base.with_inputs(values);
        (indicator.on_close_many(&bars, 0, &cvd(&bars)))
            .unwrap_or_else(|error| panic!("{}: {error:?}", case.name));
        let got = format!("{}{}", describe(&indicator), plot_csv(&indicator));
        if let Some(report) = diff_library_case(&case.expected, &got) {
            panic!("{} differs from its Pine original:\n{report}", case.name);
        }
    }
}

/// EMA 200 seeds at bar 199 and still equals the reference at the last
/// bar, 440 bars after its seed fell out of the window.
#[test]
fn a_long_ema_carries_its_value_past_the_window() {
    let bars = bars_from_bars_csv(&read("bars.csv"));
    let mut reference = quantick_indicators::ta::Ema::new(200);
    let expected: Vec<f64> = bars.iter().map(|bar| reference.push(bar.close)).collect();
    let mut ema = JsIndicator::load(script_runtime(), source("ema"))
        .expect("loads")
        .with_inputs(vec![
            quantick_indicators::InputValue::Int(200),
            quantick_indicators::InputValue::Source(quantick_indicators::SourceId::Close),
        ]);
    ema.on_close_many(&bars, 0, &cvd(&bars)).expect("runs");
    let got = ema.plots().column(PlotId::new(0));
    assert!(got[198].is_nan() && !got[199].is_nan(), "seeds on bar 199");
    assert_eq!(
        got.last().map(|v| v.to_bits()),
        expected.last().map(|v| v.to_bits())
    );
}

/// A preview runs the recursive helpers on the forming bar and keeps none of
/// it: the next closed bar reads what the last closed bar left.
#[test]
fn a_preview_leaves_the_carried_values_alone() {
    let bars = bars_from_bars_csv(&read("bars.csv"));
    let cvd = cvd(&bars);
    let run = |preview: bool| {
        let mut macd = JsIndicator::load(script_runtime(), source("macd")).expect("loads");
        macd.on_close_many(&bars[..300], 0, &cvd).expect("runs");
        if preview {
            let mut ctx = Ctx {
                bar_index: 300,
                cvd: &cvd[..=300],
            };
            macd.preview(&bars[300], &mut ctx).expect("previews");
        }
        macd.on_close_many(&bars[300..], 300, &cvd).expect("runs");
        (0..3)
            .map(|plot| macd.plots().column(PlotId::new(plot)).to_vec())
            .collect::<Vec<_>>()
    };
    assert_eq!(format!("{:?}", run(true)), format!("{:?}", run(false)));
}

#[test]
fn a_recursive_helper_skipped_on_a_bar_stops_the_script() {
    let script = r#"indicator("gated");
plot(close[0] > 5000 ? ta.ema(close, 3) : NaN, "ema");
"#;
    let bars = bars_from_bars_csv(&read("bars.csv"));
    let mut gated = JsIndicator::load(script_runtime(), script).expect("loads");
    let error = gated
        .on_close_many(&bars, 0, &cvd(&bars))
        .expect_err("a bar skips the call");
    assert!(
        error
            .message
            .contains("call ta.ema, ta.rsi, ta.atr and ta.macd on every bar, outside any if")
            || error.message.contains("fewer times than the first run"),
        "{}",
        error.message
    );
}
