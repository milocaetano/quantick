use super::*;

#[test]
fn wire_capabilities_convert_to_feed_capabilities() {
    let wire = PluginCapabilitiesWire {
        book_capture: true,
        history_paging: true,
        traded_volume: true,
        deal_counter: true,
        ohlcv_history: true,
        ohlcv_aggressor_split: false,
        native_candle_intervals: true,
        order_routing: false,
        history_retention_reached: false,
    };
    let caps: FeedCapabilities = wire.into();
    assert!(caps.transport);
    assert!(caps.book_capture);
    assert!(caps.history_paging);
    assert_eq!(caps.history_boundary, None);
    assert!(caps.traded_volume);
    assert!(caps.deal_counter);
    assert!(caps.ohlcv_history);
    assert!(!caps.ohlcv_aggressor_split);
    assert!(caps.native_candle_intervals);
    assert!(!caps.order_routing);
}
