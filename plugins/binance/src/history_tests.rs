use quantick_plugin_protocol::Decimal;

use super::*;

fn candle(open_time_ms: i64) -> PluginCandleWire {
    PluginCandleWire {
        open_time_ms,
        close_time_ms: open_time_ms,
        open: Decimal::ONE,
        high: Decimal::ONE,
        low: Decimal::ONE,
        close: Decimal::ONE,
        volume: Decimal::ONE,
        buy_volume: None,
        sell_volume: None,
        trade_count: None,
    }
}

#[test]
fn a_long_slice_goes_out_newest_first_and_only_its_end_closes_the_request() {
    let request = CandleRequest {
        request_id: 3,
        symbol: "BTCUSDT".to_owned(),
        interval_ms: 60_000,
        span_ms: 0,
        before_ms: None,
    };
    let candles: Vec<_> = (0..CANDLES_PER_FRAME as i64 + 1).map(candle).collect();
    let shape = |last_slice, complete| -> Vec<(i64, usize, bool, bool)> {
        request
            .frames(&candles, last_slice, complete)
            .into_iter()
            .map(|frame| match frame {
                PluginToHostMsg::OhlcvHistory {
                    candles,
                    is_last,
                    incomplete,
                    ..
                } => (candles[0].open_time_ms, candles.len(), is_last, incomplete),
                other => panic!("not a candle frame: {other:?}"),
            })
            .collect()
    };
    assert_eq!(
        shape(false, false),
        [(1, CANDLES_PER_FRAME, false, false), (0, 1, false, false)]
    );
    assert_eq!(
        shape(true, false),
        [(1, CANDLES_PER_FRAME, false, false), (0, 1, true, true)]
    );
}
