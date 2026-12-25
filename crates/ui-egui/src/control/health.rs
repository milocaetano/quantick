//! The window's reads for `quantick_control_handlers::health`: its frame
//! cost. Each tab answers its feed readings, loading work and panes in
//! `quantick_control_handlers::tab_doors`.

use crate::app::control_host::ControlPort;
use quantick_control_handlers::health::{FrameReading, HealthScopePort};

impl HealthScopePort for dyn ControlPort {
    const HIGH_LAG_MS: i64 = quantick_feed::timing::HIGH_LAG_MS;
    fn frame(&self) -> FrameReading {
        self.health_reads().frame_metrics()
    }
}

/// A tab lending its readings to the owner, on a fake window with no
/// application behind it.
#[cfg(test)]
#[path = "health_tests.rs"]
mod port_tests;
