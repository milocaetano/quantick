//! The execution section of `docs/plugins/EXECUTION.md` as tests a plugin runs.
//!
//! **Contract:** a [`Session`] launches a plugin the way Quantick does and speaks to
//! it; each entry of [`scenarios::ALL`] drives it through one rule and returns a
//! [`Failure`] when the rule is broken or a deadline passes. The caller implements
//! [`Broker`] over the fake broker its plugin trades with, and runs each scenario on
//! a fresh plugin and a fresh broker.
//!
//! [`FakeCore`] is this contract's reading of a core, not Quantick's core. A scenario
//! that is [`Run::Core`] is a sequence a correct core can produce and takes any
//! [`Driver`]: the application's venue runs them too (`tests/plugin_venue.rs`).
//!
//! [`FakeBroker`] and the `fake-exec-plugin` binary ([`reference`]) are the reference pair: they
//! pass every scenario, and stand in for a real plugin in the core's own tests.
//! [`Book`] is that broker without its socket, for tests in memory.
//!
//! Test code only: it owns threads, sockets and child processes, binds
//! `127.0.0.1:0` alone, and nothing that ships links it.

pub mod driver;
pub mod fake_broker;
pub mod fake_core;
pub mod reference;
pub mod scenarios;
pub mod session;

pub use driver::{Driver, ENTRY_SIZE, Market};
pub use fake_broker::{Book, FakeBroker};
pub use fake_core::FakeCore;
pub use scenarios::{AccountChange, Broker, BrokerRequest, Hold, Run, Scenario};
pub use session::{Failure, Goodbye, Limits, PluginCommand, Session};
