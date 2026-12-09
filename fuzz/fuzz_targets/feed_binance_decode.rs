#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    if let Ok(trade) = quantick_feed_binance::wire::parse_ws_message(text) {
        let _ = trade.to_trade();
    }

    if let Ok(trades) = quantick_feed_binance::wire::parse_rest(text) {
        for trade in trades {
            let _ = trade.to_trade();
        }
    }

    let _ = quantick_feed_binance::stream::decode_text(text);

    if let Ok(klines) = quantick_feed_binance::klines::parse_klines(text) {
        for kline in klines {
            let _ = kline.to_bar(quantick_feed_binance::klines::ONE_MINUTE_MS);
        }
    }

    if let Ok(snapshot) = quantick_feed_binance::depth::wire::parse_snapshot(text) {
        let _ = snapshot.to_book_snapshot(20);
    }

    if let Ok(update) = quantick_feed_binance::depth::wire::parse_update(text) {
        let _ = update.to_book_delta();
        let _ = update.to_snapshot_bridge_delta();
    }

    let _ = quantick_feed_binance::depth::stream::decode_depth_text(text);
});
