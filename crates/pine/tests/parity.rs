//! Fixed, offline oracle and application regression measurements.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable
)]
mod parity_support;
use parity_support::{bars, golden, root, run, snapshot};
use quantick_indicators::Indicator;

#[test]
fn oracle_baseline_and_determinism() {
    let report = parity_support::oracle_report();
    assert!(report.contains("matching_cells=1920/1920"), "{report}");
    // These snapshots describe the original application corpus. New market
    // scripts have independent numerical fixtures in popular_pine.rs.
    let originals = [
        "ema",
        "cvd",
        "delta_histogram",
        "vwap_cumulative",
        "zigzag",
        "range_box",
        "copilot",
        "force_bar",
        "exhaustion_reversal",
    ];
    for name in originals {
        let path = root().join(format!("../../ui-egui/scripts/{name}.pine"));
        let source = std::fs::read_to_string(&path).unwrap();
        let data = bars("tick");
        let first = snapshot(&run(&source, &data));
        assert_eq!(first, snapshot(&run(&source, &data)));
        golden(
            &format!("app-{}.txt", path.file_stem().unwrap().to_str().unwrap()),
            &first,
        );
    }
}

#[test]
fn corpus_measurement_baseline() {
    let first = parity_support::corpus_report();
    assert_eq!(first, parity_support::corpus_report());
    golden("corpus-report.txt", &first);
}

#[test]
fn activity_fixture_flow_has_independent_expected_values() {
    for tape in parity_support::TAPES {
        let data = bars(tape);
        let source = "//@version=5\nindicator(\"flow\")\nplot(buy_volume)\nplot(sell_volume)\nplot(delta)\nplot(cvd)\nplot(trade_count)\n";
        let script = run(source, &data);
        let mut cvd = 0.0;
        for (i, bar) in data.iter().enumerate() {
            let buy = (3 + i % 5) as f64;
            let sell = if *tape == "volume" {
                12.0 - buy
            } else {
                (2 + i % 4) as f64
            };
            cvd += buy - sell;
            let count = if *tape == "tick" {
                10.0
            } else {
                (5 + i % 13) as f64
            };
            assert_eq!(
                (bar.buy_volume, bar.sell_volume, bar.trade_count),
                (buy, sell, count)
            );
            for (column, expected) in [buy, sell, buy - sell, cvd, count].iter().enumerate() {
                assert_eq!(
                    script
                        .plots()
                        .column(quantick_indicators::PlotId::new(column))[i],
                    *expected
                );
            }
        }
    }
}

#[test]
fn macd_oracle_parity() {
    let report = parity_support::oracle_report();
    assert!(report.contains("matching_cells=1920/1920"), "{report}");
    assert!(report.contains("rejected_cells=0/1920"), "{report}");
}
