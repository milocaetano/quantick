use super::*;
use serde_json::json;

#[test]
fn inputs_default_what_they_may_and_refuse_extra_fields() {
    let open: MarketOpenInput =
        serde_json::from_value(json!({"feed": "binance", "symbol": "BTCUSDT"})).unwrap();
    assert_eq!(
        (open.bar, open.workspace, open.background),
        (None, None, false)
    );
    assert!(serde_json::from_value::<MarketOpenInput>(json!({"feed": "binance"})).is_err());
    assert!(
        serde_json::from_value::<MarketOpenInput>(
            json!({"feed": "binance", "symbol": "BTCUSDT", "tab": 1})
        )
        .is_err()
    );
    let palette: MarketPaletteOpenInput = serde_json::from_value(json!({})).unwrap();
    assert_eq!(palette.query, "");
    assert!(serde_json::from_value::<CatalogRemoveInput>(json!({"feed": "binance"})).is_err());
}

#[test]
fn removing_writes_the_desk_and_opening_does_not() {
    assert_eq!(CATALOG_REMOVE.permissions, DESK_PERMISSIONS);
    assert_eq!(CATALOG_ADD.permissions, DESK_PERMISSIONS);
    assert_eq!(MARKET_OPEN.permissions, LAYOUT_PERMISSIONS);
    assert_eq!(
        CATALOG_REMOVE.posture.persistence,
        EffectPersistence::Durable
    );
}
