use super::*;

/// The scenario hook hands out a connector the route can connect: it
/// builds a venue trading the symbol asked for.
#[test]
fn staged_broker_connects_a_venue() {
    let mut connector = staged_broker(true, 7, Decimal::from(100));
    assert!(
        connector.connect("WINZ26").is_some(),
        "a staged connector builds its venue on the first connect"
    );
}
