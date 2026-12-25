//! The control plane's hosting that needs no toolkit: the clock a capture is
//! stamped by, and the application-thread read port a dispatched read runs
//! through.
//!
//! The contract, the registries and the families that dock into them are
//! `quantick_control_handlers`' and `quantick_control_host`'s, generic over
//! the host they read. What lives here is what those crates may not do
//! themselves: read the wall clock, and draw the entropy a bundle's
//! identifiers come from. The window lends itself as the host
//! (`quantick_control_handlers::standard::StandardHost`), so nothing here
//! names a painted surface.

pub mod contract;
pub mod docs;
pub mod evidence;
pub mod feed;
pub mod gateway;
#[cfg(any(feature = "control-harness", feature = "test-support", test))]
pub mod launch;

use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use quantick_control_host::clock::HostClock;

use crate::metrics;

/// The clock a capture is stamped and timed by: the process wall clock, and a
/// monotonic clock measured from its first reading.
pub struct SystemClock;

impl HostClock for SystemClock {
    fn unix_ms(&self) -> i64 {
        metrics::wall_clock_ms()
    }

    fn monotonic(&self) -> Duration {
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        ORIGIN.get_or_init(metrics::instant_now).elapsed()
    }
}
