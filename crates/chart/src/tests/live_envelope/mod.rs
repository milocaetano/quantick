//! The live envelope exercised through the real workers: the burst test
//! ([`burst`]) and the measurement harness ([`measure`]).
//!
//! Here rather than beside the envelope (`quantick_backpressure::envelope`):
//! the workers read the envelope's caps, and these tests drive both workers,
//! which only this crate sees together.

mod burst;
mod measure;
