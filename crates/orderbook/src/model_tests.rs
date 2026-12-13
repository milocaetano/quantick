use super::*;

#[test]
fn level_rejects_non_positive_price() {
    assert_eq!(
        BookLevel::new(Decimal::ZERO, Decimal::ONE),
        Err(BookError::InvalidPrice {
            side: None,
            price: Decimal::ZERO,
        })
    );
    assert!(matches!(
        BookLevel::new(-Decimal::ONE, Decimal::ONE),
        Err(BookError::InvalidPrice { .. })
    ));
}

#[test]
fn level_rejects_negative_quantity_but_accepts_zero() {
    assert!(matches!(
        BookLevel::new(Decimal::ONE, -Decimal::ONE),
        Err(BookError::InvalidQuantity { .. })
    ));
    assert_eq!(
        BookLevel::new(Decimal::ONE, Decimal::ZERO)
            .unwrap()
            .quantity(),
        Decimal::ZERO
    );
}
