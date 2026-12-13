use super::*;

#[test]
fn public_constants_match_binance_contract() {
    assert_eq!(MAX_DEPTH_LIMIT, 5_000);
    assert_eq!(BINANCE_DEPTH_REST_BASE, "https://api.binance.com");
}
