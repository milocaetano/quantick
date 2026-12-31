use quantick_plugin_protocol::{Decimal, PluginTradeSide};

use super::*;

fn at(ms: &[i64]) -> Vec<Trade> {
    ms.iter()
        .enumerate()
        .map(|(id, &timestamp_ms)| Trade {
            agg_id: id as u64,
            timestamp_ms,
            price: Decimal::ONE,
            quantity: Decimal::ONE,
            side: PluginTradeSide::Buy,
        })
        .collect()
}

#[test]
fn a_frame_never_splits_a_millisecond_that_fits_in_one() {
    for (times, sizes) in [
        (&[1, 2, 3, 4][..], &[2, 2][..]),
        (&[1, 2, 2, 3], &[1, 2, 1]),
        (&[5, 5, 5, 5, 5], &[2, 2, 1]),
        (&[], &[0]),
    ] {
        let trades = at(times);
        let cut: Vec<usize> = frames(&trades, 2).iter().map(|frame| frame.len()).collect();
        assert_eq!(cut, sizes, "{times:?}");
    }
}
