#![cfg_attr(
    not(any(test, feature = "test-support")),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]
//! Backpressure between an owner and the worker it feeds: bounded command
//! admission, parking and folding when the channel is full, and the
//! owner-local progress diagnostics that show it holding.
//!
//! [`backlog`] is the queue discipline — park, fold, count, never drop — and
//! [`progress`] publishes the counts. Neither reads a clock or spawns
//! anything: the owner installs a [`progress::ProgressClock`] and says, at
//! the end of a worker's life, whether its thread unwound; [`worker`] is the
//! port its host starts threads and reads the clock through. The chart's
//! indicator and book workers run on this; a backtest driving the same
//! workers without a window would too.

pub mod backlog;
pub mod envelope;
pub mod progress;
pub mod worker;
