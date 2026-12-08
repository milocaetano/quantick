//! Every registered bar rule labels a print stamped before the latest print it took
//! (`BarBuilderDiagnostics::late_prints`), whatever it does with the print.

use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_engine::{fixture, golden};

const IN_ORDER: &str = include_str!("fixtures/time_trades.csv");
const LATE: &str = include_str!("fixtures/time_late_trades.csv");
const OUT_OF_ORDER: &str = include_str!("fixtures/time_out_of_order_trades.csv");

#[test]
fn every_rule_counts_the_earlier_stamped_prints() {
    for definition in BUILTIN_BARS.definitions() {
        for (tape, csv, late) in [
            ("in order", IN_ORDER, 0),
            ("late, trades 4 and 7", LATE, 2),
            (
                "out of order, trades 3 and 7; a stamp tie is not late",
                OUT_OF_ORDER,
                2,
            ),
        ] {
            let trades = fixture::parse_trades(csv).unwrap();
            let mut builder = definition.default_config().build();
            let _ = golden::replay(&mut *builder, &trades);
            assert_eq!(
                builder.diagnostics().late_prints,
                late,
                "{} over {tape}",
                definition.id
            );
        }
    }
}
