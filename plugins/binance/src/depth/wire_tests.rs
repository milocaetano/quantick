use super::*;

#[test]
fn quantity_zero_is_valid_and_exact() {
    let update =
        parse_update(r#"{"E":1,"s":"BTCUSDT","U":10,"u":10,"b":[["1.2300","0.0000"]],"a":[]}"#)
            .unwrap();
    assert_eq!(update.bids[0].price, Decimal::new(12300, 4));
    assert_eq!(update.bids[0].quantity, Decimal::ZERO);
}

#[test]
fn rejects_negative_quantity() {
    let error = parse_update(r#"{"E":1,"s":"BTCUSDT","U":10,"u":10,"b":[["1","-0.1"]],"a":[]}"#)
        .unwrap_err();
    assert!(matches!(error, DepthWireError::NegativeQuantity { .. }));
}

#[test]
fn rejects_reversed_update_range() {
    let error = parse_update(r#"{"E":1,"s":"BTCUSDT","U":11,"u":10,"b":[],"a":[]}"#).unwrap_err();
    assert_eq!(
        error,
        DepthWireError::InvalidUpdateRange {
            first_update_id: 11,
            final_update_id: 10
        }
    );
}
