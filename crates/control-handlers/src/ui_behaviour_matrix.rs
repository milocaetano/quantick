//! The joined UI behaviour matrix: the `BEHAVIOURS` of each handler module
//! whose manifest row ends `ui: BEHAVIOURS`. The join lives here, beside `retry_matrix` and
//! `schema_documents`, because only this crate can name the handler modules.

use quantick_operability::UiBehaviour;
use quantick_operability::registry::{flatten, total};

/// The `BEHAVIOURS` of each family whose manifest row ends `ui: BEHAVIOURS`,
/// in manifest order: rows that dock beside their calls' handlers.
macro_rules! docked_rows {
    ($args:tt $($family:ident {
        wire: $wire:tt, handlers: $handlers:tt, actions: $actions:tt $(, ui: $ui:ident)?
    })*) => {
        const DOCKED: &[&[UiBehaviour]] = &[$($(docked_rows!(@rows $family $ui),)?)*];
    };
    (@rows $family:ident BEHAVIOURS) => {
        crate::$family::BEHAVIOURS
    };
}

quantick_control_wire::control_families!(docked_rows);

const TOTAL: usize = total(DOCKED);
// A static: the joined rows outgrew what a const array may copy.
static JOINED: [UiBehaviour; TOTAL] = flatten(DOCKED);

/// Every supported UI behaviour, in the order the matrix renders.
///
/// Grouped by what the trader is doing rather than by which registry
/// registered it, because "what can I not do without a mouse" is the
/// question this answers.
pub const UI_BEHAVIOURS: &[UiBehaviour] = &JOINED;

/// The committed contents of `docs/control-plane/ui-behaviour-matrix.md`.
pub fn ui_behaviour_matrix_markdown() -> String {
    quantick_operability::matrix::ui_behaviour_matrix_markdown(UI_BEHAVIOURS)
}

#[cfg(test)]
#[path = "ui_behaviour_matrix_tests.rs"]
mod ui_behaviour_matrix_tests;
