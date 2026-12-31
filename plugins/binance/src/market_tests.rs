use super::*;

#[test]
fn futures_identity_never_leaks_the_display_suffix_to_binance() {
    assert_eq!(BinanceMarket::UsdM.wire_symbol("btcusdt.p"), "BTCUSDT");
    assert_eq!(BinanceMarket::UsdM.display_symbol("BTCUSDT.P"), "BTCUSDT.p");
    assert_eq!(BinanceMarket::Spot.display_symbol("BTCUSDT"), "BTCUSDT");
    assert_eq!(BinanceMarket::UsdM.rest_prefix(), "/fapi/v1");
    assert_ne!(
        BinanceMarket::UsdM.trade_ws_base(),
        BinanceMarket::UsdM.depth_ws_base()
    );
    assert_eq!(BinanceMarket::UsdM.max_depth(), 1_000);
    assert_eq!(BinanceMarket::UsdM.history_expired_code(), Some(-4166));
    assert_eq!(BinanceMarket::Spot.history_expired_code(), None);
}
