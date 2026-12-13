//! Capture and staging adapter proofs for the feature-gated quick-range host.
#![cfg(any(feature = "quick-range-harness", test))]
#[cfg(test)]
use super::*;

#[cfg(test)]
#[path = "launch_tests.rs"]
mod launch_tests;

#[cfg(test)]
mod stage_tests;
