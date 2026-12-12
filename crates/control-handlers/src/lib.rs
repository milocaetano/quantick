//! The control plane's handler families, over headless ports.
//!
//! A family here is everything a capability decides: how its input is parsed
//! and validated, what it refuses and in which words, what it asks the window
//! to do, and what it answers. What it may *not* do is name the window. Each
//! family declares the narrow port it reads or acts through — a trait that
//! speaks headless types only: the wire shapes in [`wire`],
//! the chart model in `quantick-chart`, the history vocabulary in
//! `quantick-sources`, the marks in `quantick-drawings`, or a plain struct
//! of its own. The application keeps one adapter per port that reads its
//! panes and tabs into those types. The manifest `control_families!`, owned by
//! `quantick-control-wire`, lists each family.
//!
//! Register functions are generic over the host and the access type, the
//! registries in `quantick-control-host` already are, so the window docks a
//! family with the same call a test docks it into a fake with.
//!
//! Nothing here reads a clock: a handler that stamps an event or a page is
//! handed the time, or asks its port to stamp it.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

macro_rules! handler_modules {
    ($args:tt $($family:ident {
        wire: $wire:tt, handlers: [$($visibility:vis $handler:ident),*], actions: $actions:tt $(, ui: BEHAVIOURS)?
    })*) => {
        $($($visibility mod $handler;)*)*
    };
}

pub use quantick_control_wire::control_families;

// The shared kernel, re-exported so a caller's path names this crate.
#[doc(hidden)]
pub use quantick_control_kernel::{ids, spec_text};
pub use quantick_control_kernel::{
    addressed_pane, axis_pane, lend, local_invoke, market_tab, owner_fault, pane_marks,
    window_act,
};
use quantick_control_kernel::tabs;

// A plain `mod`, like the wire crate's `manifest`: its exported macro is then
// reachable by path.
mod families;

crate::control_families!(handler_modules);

pub mod call;
pub mod ui_behaviour_matrix;
pub use quantick_control_wire as wire;

pub(crate) use quantick_control_kernel::invalid;
pub(crate) use tabs::per_open_tab;
pub use tabs::{JournalAccess, OpenTabs, TabDirectory, tab_index};

#[cfg(test)]
mod canvas_tests;
#[cfg(test)]
mod local_invoke_tests;
#[cfg(test)]
mod market_tab_tests;
#[cfg(test)]
mod scratch {
    quantick_test_support::scratch!();
}
#[cfg(test)]
mod test_support;
