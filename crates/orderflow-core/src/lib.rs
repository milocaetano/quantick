#![cfg_attr(
    not(any(test, feature = "test-support")),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]
//! The order-flow capture core: what the L2 book and the prints leave behind,
//! with no look, layout or projection in it.
//!
//! Contract: the liquidity history, its grouping and interaction reads, the
//! `FlowRead` an agent consumes and the bar timeline depend on `engine` and
//! `orderbook` only. No renderer, wall clock, thread or network; the caller
//! tells it the time. Owner: `quantick-orderflow` builds the chart's view on
//! it and re-exports every module here under its old path.

pub mod capture;
pub mod constants;
pub mod flow_read;
pub mod grouping;
pub mod heat_profile;
pub mod history;
mod in_force;
pub mod interaction;
pub mod lane_side;
pub mod lane_window;
pub mod scale;
pub mod tape_clock;
pub mod timeline;

#[cfg(test)]
mod lane_window_tests;

#[cfg(test)]
mod tape_clock_tests;
