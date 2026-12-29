//! The control plane's handler families, over headless ports.
//!
//! A family here is everything a capability decides: how its input is parsed
//! and validated, what it refuses and in which words, what it asks the window
//! to do, and what it answers. What it may *not* do is name the window. Each
//! family declares the narrow port it reads or acts through — a trait that
//! speaks headless types only: the wire shapes in `quantick-control-wire`,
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
macro_rules! handler_modules {
    ($args:tt $($family:ident {
        wire: $wire:tt, handlers: [$($visibility:vis $handler:ident),*], actions: $actions:tt $(, ui: BEHAVIOURS)?
    })*) => {
        $($($visibility mod $handler;)*)*
    };
}

mod ids;
// A plain `mod`, like the wire crate's `manifest`: its exported macro is then
// reachable by path.
mod families;

quantick_control_wire::control_families!(handler_modules);

#[cfg(test)]
mod behaviour_names_tests;
pub mod built_in;
pub mod call;
mod flow_pane_doors;
pub mod lend;
pub mod local_invoke;
pub mod owner_fault;
mod pane_doors;
mod spec_text;
pub mod tab_doors;
pub mod tab_views;
pub mod ui_behaviour_matrix;
pub mod window_act;

pub(crate) use tabs::per_open_tab;
pub use tabs::{JournalAccess, OpenTabs, TabDirectory, pane_side_dto, tab_index};

/// A malformed input or an unencodable answer, as every family refuses it.
pub(crate) fn invalid(error: impl ToString) -> quantick_control::error::ControlError {
    quantick_control::error::ControlError::invalid_request(error.to_string())
}

#[cfg(test)]
mod canvas_tests;
#[cfg(test)]
#[path = "lib_tests.rs"]
mod scratch;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

// The test binary counts heap work per thread (`work_meter`), which the
// contract's allocation observations read; production keeps the system
// allocator.
#[cfg(test)]
#[global_allocator]
static TEST_ALLOCATOR: quantick_engine::work_meter::Counting =
    quantick_engine::work_meter::Counting;
