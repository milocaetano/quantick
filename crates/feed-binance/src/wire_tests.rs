use super::*;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

#[test]
fn rest_array_parses_and_maps() {
    let json = r#"[
            {"a":26129,"p":"36000.10","q":"0.005","f":27781,"l":27781,"T":1700000000000,"m":true,"M":true},
            {"a":26130,"p":"36000.20","q":"0.010","f":27782,"l":27783,"T":1700000000200,"m":false,"M":true}
        ]"#;
    let raw = parse_rest(json).unwrap();
    assert_eq!(raw.len(), 2);

    let t0 = raw[0].to_trade().unwrap();
    assert_eq!(t0.agg_id, 26129);
    assert_eq!(t0.price, dec("36000.10"));
    assert_eq!(t0.quantity, dec("0.005"));
    assert_eq!(t0.timestamp_ms, 1_700_000_000_000);
    // buyer is maker => aggressor is the seller.
    assert_eq!(t0.side, Side::Sell);

    let t1 = raw[1].to_trade().unwrap();
    assert_eq!(t1.side, Side::Buy);
}

#[test]
fn ws_message_ignores_envelope_fields() {
    let json = r#"{"e":"aggTrade","E":1700000000450,"s":"BTCUSDT","a":26131,
            "p":"35999.80","q":"1.200","f":27784,"l":27790,"T":1700000000450,"m":false,"M":true}"#;
    let raw = parse_ws_message(json).unwrap();
    assert_eq!(raw.agg_id, 26131);
    let t = raw.to_trade().unwrap();
    assert_eq!(t.price, dec("35999.80"));
    assert_eq!(t.quantity, dec("1.200"));
    assert_eq!(t.side, Side::Buy);
}

#[test]
fn invalid_price_is_a_map_error_not_a_panic() {
    let raw = AggTrade {
        agg_id: 7,
        price: "not-a-number".to_string(),
        quantity: "1.0".to_string(),
        trade_time_ms: 0,
        is_buyer_maker: false,
    };
    let err = raw.to_trade().unwrap_err();
    assert_eq!(
        err,
        MapError::Price {
            agg_id: 7,
            value: "not-a-number".to_string()
        }
    );
}
