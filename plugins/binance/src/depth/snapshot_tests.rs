use super::*;

#[test]
fn public_constants_match_binance_contract() {
    assert_eq!(MAX_DEPTH_LIMIT, 5_000);
    let spot = crate::BinanceMarket::Spot;
    assert_eq!(spot.rest_base(), "https://api.binance.com");
}
