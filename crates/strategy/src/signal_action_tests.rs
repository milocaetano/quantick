//! An order is read from the trader's or a call's words, and each word that
//! cannot make one is refused in words the trader reads.

use crate::{OrderQuantity, OrderWordsError, SignalOrder};
use rust_decimal::Decimal;

#[test]
fn a_size_or_the_ticket_word_with_distances_makes_an_order() {
    let order = SignalOrder::parse(Some(" 2 "), Some("1.5"), None).expect("an order");
    assert_eq!(order.quantity, OrderQuantity::Fixed(Decimal::from(2)));
    assert_eq!(order.stop, Decimal::new(15, 1));
    assert_eq!(
        order.gain,
        Decimal::ZERO,
        "a distance left out places no leg"
    );
    let ticket = SignalOrder::parse(Some("Ticket"), None, None).expect("the ticket's size");
    assert_eq!(ticket.quantity, OrderQuantity::Ticket);
}

#[test]
fn an_order_without_a_quantity_is_refused() {
    let refused = SignalOrder::parse(None, Some("1"), None).expect_err("no quantity");
    assert_eq!(refused, OrderWordsError::NoQuantity);
    assert_eq!(
        refused.to_string(),
        "an order needs a quantity: a size or `ticket`"
    );
}

#[test]
fn a_quantity_neither_a_size_nor_the_ticket_word_is_refused() {
    let refused = SignalOrder::parse(Some("lots"), None, None).expect_err("not a size");
    assert_eq!(refused, OrderWordsError::Quantity("lots".to_owned()));
    assert_eq!(
        refused.to_string(),
        "`quantity` must be a size or `ticket`, got `lots`"
    );
}

#[test]
fn a_distance_that_is_not_a_decimal_is_refused_by_its_field() {
    let refused = SignalOrder::parse(Some("1"), None, Some("far")).expect_err("not a decimal");
    let expected = OrderWordsError::Price {
        field: "gain",
        text: "far".to_owned(),
    };
    assert_eq!(refused, expected);
    assert_eq!(
        refused.to_string(),
        "`gain` must be a decimal price, got `far`"
    );
}
