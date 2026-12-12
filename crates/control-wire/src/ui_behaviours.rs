//! Every supported UI behaviour as one table: one file of rows per family,
//! joined. The order of [`FAMILIES`] is the order the matrix renders and a
//! reviewer reads. Read [`quantick_operability`] for why the rows are written
//! and the drift guard is mechanical.
//!
//! Adding a behaviour is a row in the family it belongs to: a file here, or
//! the `BEHAVIOURS` of a handler module whose manifest row ends
//! `ui: BEHAVIOURS`, which `quantick-control-handlers`' `ui_behaviour_matrix`
//! joins after every file's rows in manifest order. The
//! guard tells you when a row is missing — it names the registry entry
//! nothing claims — and it will not tell you what the row should say, because
//! that is the decision the table exists to record: either a capability
//! performs the behaviour, or somebody has written down why none does.

use quantick_operability::{ExclusionClass, Mapping, Source, UiBehaviour};

/// One capability, as a slice, because [`Mapping::Capabilities`] takes the
/// plural case as the general one.
macro_rules! capability {
    ($($id:literal),+ $(,)?) => {
        Mapping::Capabilities(&[$($id),+])
    };
}

/// An exclusion, spelled once per class so a row reads as prose.
macro_rules! excluded {
    ($class:ident, $reason:literal) => {
        Mapping::Excluded {
            class: ExclusionClass::$class,
            reason: $reason,
        }
    };
}

mod chart;
mod control;
mod drawings;
mod indicators;
mod layers;
mod replay;
mod script_editor;
mod strategy_describe;
mod strategy_desk;
mod trading;
mod workspace;

/// Every family's rows, in the order the matrix renders them.
///
/// A family that owns rows in two places in that reading declares two slices
/// rather than one: where a row is declared cannot move a line of the document.
pub const FAMILIES: &[&[UiBehaviour]] = &[
    control::WINDOW_AND_TABS,
    replay::ROWS,
    control::LAYOUT_TABS,
    chart::CANVAS,
    layers::ROWS,
    chart::HISTORY,
    indicators::ROWS,
    script_editor::ROWS,
    strategy_describe::ROWS,
    strategy_desk::ROWS,
    trading::ROWS,
    control::FEED_RECOVERY,
    drawings::TOOL_RAIL,
    drawings::OBJECTS,
    workspace::DESK,
    workspace::BOOK,
    workspace::MANAGE,
    control::CHROME,
];
