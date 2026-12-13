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
#[path = "staged_broker_tests.rs"]
mod staged_broker_tests;
