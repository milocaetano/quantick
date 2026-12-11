//! The application's snapshot projection registry.
//!
//! The registry itself — scope validation, revision tracking, the capture
//! budget — is headless and lives in `quantick_control_host::projection`. What
//! stays here is what only the application can supply: the host state its
//! projectors read (the window's [`ControlWindow`] port) and the clock
//! ([`SystemClock`]).

/// A static module or scope ID that failed validation: a registration error.
pub(crate) fn invalid_static_id<E: std::fmt::Debug>(
    error: E,
) -> quantick_control_host::projection::ProjectionRegistryError {
    quantick_control_host::projection::ProjectionRegistryError::InvalidDescriptor(format!(
        "invalid static identifier: {error:?}"
    ))
}

use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use quantick_control_host::{clock::HostClock, projection};

use crate::{app::ControlWindow, metrics};

pub(crate) use quantick_control_host::projection::{CaptureContext, ProjectionRegistryError};

/// The projection registry over the running application: the generic
/// registry with the window's port as its host, which every family docks
/// into.
pub(crate) type ProjectionRegistry = projection::ProjectionRegistry<ControlWindow>;

/// The clock a capture is stamped and timed by: the process wall clock, and a
/// monotonic clock measured from its first reading.
pub(crate) struct SystemClock;

impl HostClock for SystemClock {
    fn unix_ms(&self) -> i64 {
        metrics::wall_clock_ms()
    }

    fn monotonic(&self) -> Duration {
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        ORIGIN.get_or_init(Instant::now).elapsed()
    }
}
