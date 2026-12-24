//! The execution section of `docs/plugins/PROTOCOL.md` as tests a plugin runs.
//!
//! **Contract:** [`FakeCore`] launches a plugin the way Quantick does and speaks
//! to it; each entry of [`scenarios::ALL`] drives it through one rule and
//! returns a [`Failure`] when the rule is broken or a deadline passes. The
//! caller implements [`Broker`] over the fake broker its plugin trades with, and
//! runs each scenario on a fresh plugin and a fresh broker.
//!
//! [`FakeBroker`] and the `fake-exec-plugin` binary are the reference pair: they
//! pass every scenario, and stand in for a real plugin in the core's own tests.
//! [`Book`] is that broker without its socket, for tests in memory. A scenario
//! marked `core` is a sequence a correct core can produce, so it may also drive a
//! core and a plugin together.
//! Test code only: it owns threads, sockets and child processes, binds
//! `127.0.0.1:0` alone, and nothing that ships links it.

pub mod fake_broker;
pub mod fake_core;
pub mod scenarios;

pub use fake_broker::{Answer, Book, BrokerSetup, FakeBroker};
pub use fake_core::{Failure, FakeCore, Goodbye, Limits, PluginCommand};
pub use scenarios::{Broker, BrokerRequest, Hold, Market, Scenario};
