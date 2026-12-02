//! Display timezone: a fixed UTC offset applied only when rendering trade times.
//!
//! The type lives in `quantick_engine::civil`, beside the civil-date law the
//! paper report cuts on; the name stays here so the chart axis, the workspace
//! file and the control plane keep one address for it.

pub use quantick_engine::civil::TzOffset;
