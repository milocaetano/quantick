#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    if let Ok(quantick_feed_hyperliquid::TradeMessage::Trades(trades)) =
        quantick_feed_hyperliquid::parse_trade_message(text)
    {
        let mut mapper = quantick_feed_hyperliquid::TradeMapper::new("BTC");
        let _ = mapper.map_batch(trades);
    }

    if let Ok(trades) = quantick_feed_hyperliquid::parse_rest_trades(text) {
        let mut mapper = quantick_feed_hyperliquid::TradeMapper::new("BTC");
        let _ = mapper.map_batch(trades);
    }

    if let Ok(quantick_feed_hyperliquid::depth::BookMessage::Book(image)) =
        quantick_feed_hyperliquid::depth::parse_book_message(text)
    {
        let mut mapper = quantick_feed_hyperliquid::depth::BookMapper::new("BTC", 1);
        let _ = mapper.map(&image);
    }

    if let Ok(quantick_feed_hyperliquid::candles::CandleReply::Snapshot { candles, .. }) =
        quantick_feed_hyperliquid::candles::parse_candle_reply(text)
    {
        for candle in candles {
            let _ = candle.to_bar(quantick_feed_hyperliquid::ONE_MINUTE_MS);
        }
    }
});
