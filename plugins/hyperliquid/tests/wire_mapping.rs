//! Recorded public payloads cover the real wire shapes without network access.

use quantick_plugin_hyperliquid::book::{BookFrame, BookMapper, BookMessage, parse_book_message};
use quantick_plugin_hyperliquid::wire::{
    TradeMapper, TradeMessage, parse_rest_trades, parse_trade_message,
};
use quantick_plugin_protocol::{Decimal, PluginTradeSide};

const REST_TRADES: &str = include_str!("fixtures/rest_recent_trades.json");
const WS_TRADES: &str = include_str!("fixtures/ws_trades.json");
const WS_BOOK: &str = include_str!("fixtures/ws_l2_book.json");

#[test]
fn recorded_rest_window_maps_oldest_first_with_true_aggressor_sides() {
    let raw = parse_rest_trades(REST_TRADES).expect("recorded REST trades decode");
    let mut mapper = TradeMapper::new("BTC");
    let batch = mapper.map_batch(raw);

    assert!(batch.errors.is_empty());
    assert_eq!(batch.trades.len(), 2);
    assert!(batch.trades[0].timestamp_ms < batch.trades[1].timestamp_ms);
    assert_eq!(batch.trades[0].side, PluginTradeSide::Buy);
    assert_eq!(batch.trades[1].side, PluginTradeSide::Sell);
    assert_eq!(batch.trades[1].quantity, Decimal::new(18, 4));
}

#[test]
fn recorded_websocket_trade_batch_is_sorted_by_the_mapper() {
    let TradeMessage::Trades(raw) =
        parse_trade_message(WS_TRADES).expect("recorded trade frame decodes")
    else {
        panic!("expected trades channel");
    };
    let mut mapper = TradeMapper::new("BTC");
    let batch = mapper.map_batch(raw);
    assert_eq!(batch.trades.len(), 2);
    assert_eq!(batch.trades[0].side, PluginTradeSide::Sell);
    assert_eq!(batch.trades[1].side, PluginTradeSide::Buy);
    assert_eq!(batch.trades[0].trade_id.as_deref(), Some("643901415284239"));
}

#[test]
fn recorded_l2_image_becomes_a_limited_neutral_snapshot() {
    let BookMessage::Book(image) = parse_book_message(WS_BOOK).expect("recorded book decodes")
    else {
        panic!("expected l2Book channel");
    };
    let mut mapper = BookMapper::new("BTC");
    let Some(BookFrame::Snapshot {
        time_ms,
        bids,
        asks,
    }) = mapper.map(&image).expect("book maps")
    else {
        panic!("expected first image snapshot");
    };
    assert_eq!(time_ms, 1_785_648_733_832);
    assert_eq!((bids.len(), asks.len()), (3, 3));
}
