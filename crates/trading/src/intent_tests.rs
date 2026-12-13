use super::*;

/// An order's rungs read the fitted plan; the position's rungs read its
/// working legs as they are, even when the position has since grown.
#[test]
fn rung_parts_fit_an_orders_plan_and_keep_the_positions_legs() {
    let rung = |quantity: i64| ExitPart {
        quantity: Some(Decimal::from(quantity)),
        stop_loss: Some(Decimal::from(90)),
        take_profit: None,
    };
    let ladder = Bracket::ladder(&[rung(1), rung(2)]).expect("a valid ladder");
    let sizes = |owner: BracketTarget| -> Vec<Option<Decimal>> {
        owner
            .rung_parts(&ladder, Decimal::from(5))
            .iter()
            .map(|part| part.quantity)
            .collect()
    };
    let as_written = vec![Some(Decimal::ONE), Some(Decimal::TWO)];
    assert_eq!(
        sizes(BracketTarget::Order(OrderId(7))),
        vec![Some(Decimal::ONE), Some(Decimal::from(4))],
        "an order's plan is fitted to its size"
    );
    assert_eq!(
        sizes(BracketTarget::Position),
        as_written,
        "a position's legs keep their real size"
    );
}
