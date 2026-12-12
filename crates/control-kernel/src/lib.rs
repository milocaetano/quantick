//! The control plane's shared kernel: what every handler family in
//! `quantick-control-handlers` speaks through, and nothing a family decides.
//!
//! Contract: the call plumbing (`local_invoke`, `spec_text`, `ids`),
//! the tab directory and journal access (`tabs`), the window's lending
//! (`lend`, `window_act`, `owner_fault`) and the narrow ports a pane or tab
//! answers (`addressed_pane`, `axis_pane`, `pane_marks`, `market_tab`).
//! Owner: this crate. It names no handler family; the families depend on it,
//! never the reverse, and `quantick-control-handlers` re-exports each module
//! so a caller's path is the same either side of the move.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod addressed_pane;
pub mod axis_pane;
#[doc(hidden)]
pub mod ids;
pub mod lend;
pub mod local_invoke;
pub mod market_tab;
pub mod owner_fault;
pub mod pane_marks;
#[doc(hidden)]
pub mod spec_text;
pub mod tabs;
pub mod window_act;

pub(crate) use quantick_control_wire as wire;

pub use tabs::{JournalAccess, OpenTabs, TabDirectory, tab_index};

/// A malformed input or an unencodable answer, as every family refuses it.
pub fn invalid(error: impl ToString) -> quantick_control::error::ControlError {
    quantick_control::error::ControlError::invalid_request(error.to_string())
}
