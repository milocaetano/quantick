//! The MetaTrader venue's staged fake, built for the account-route scenarios.
//!
//! `quantick-ui-egui`'s `scenario-harness` stages a broker route through this one
//! call, so the app names the trading port and never the venue crate.

use quantick_trading::BrokerConnector;
use rust_decimal::Decimal;

/// A staged MetaTrader connector: a demo or real account under `magic`, whose
/// position opens at `entry`.
#[must_use]
pub fn staged_broker(demo: bool, magic: u64, entry: Decimal) -> Box<dyn BrokerConnector> {
    Box::new(quantick_broker_mt5::fake::StagedConnector::new(
        demo, magic, entry,
    ))
}

#[cfg(test)]
mod tests {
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
}
