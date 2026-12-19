//! The `interaction` module's scopes: what the pointer is over and what the
//! trader has selected. The window resolves both from what it painted; this
//! module owns their identity, permissions and revision.

use quantick_control::{
    id::{ModuleId, SnapshotScopeId},
    registry::ModuleDescriptor,
};
use quantick_control_host::projection::{
    CaptureContext, ProjectionRegistry, ProjectionRegistryError,
};

use quantick_control::wire::wire_usize;
use quantick_control_wire::interaction::{
    CursorSnapshot, JournaledTradeSelectionSnapshot, PaperTradeSelectionSnapshot, SelectionSnapshot,
};
use quantick_paper::report::chart_trades::ChartPick;

/// The ledger's chart pick when it is a row of this session, as the
/// selection publishes it; a journaled row is `journaled_trade`.
#[must_use]
pub fn session_trade_selection(pick: Option<ChartPick<'_>>) -> Option<PaperTradeSelectionSnapshot> {
    let ChartPick::Session(row_index) = pick? else {
        return None;
    };
    Some(PaperTradeSelectionSnapshot {
        row_index: wire_usize(row_index),
        provenance: "paper_trading_session_ledger".to_owned(),
    })
}

/// The ledger's chart pick when it is a journaled row, as the selection
/// publishes it; a row of this session is `paper_trade_row`.
#[must_use]
pub fn journaled_trade_selection(
    pick: Option<ChartPick<'_>>,
) -> Option<JournaledTradeSelectionSnapshot> {
    let ChartPick::Journaled(session, at) = pick? else {
        return None;
    };
    Some(JournaledTradeSelectionSnapshot {
        session: session.as_str().to_owned(),
        opened_unix_ms: at.opened_ms,
        closed_unix_ms: at.closed_ms,
        nth: at.nth,
    })
}

pub const CURSOR_SCOPE_ID: &str = "interaction.cursor";
pub const SELECTION_SCOPE_ID: &str = "interaction.selection";
const MODULE_ID: &str = "interaction";
const SCHEMA_VERSION: u32 = 1;

/// What the window reads the interaction scopes through.
pub trait InteractionLens<H: ?Sized> {
    /// What is under the pointer on the active tab.
    fn cursor(host: &H) -> CursorSnapshot;
    /// The selected drawing and paper-trade row.
    fn selection(host: &H) -> SelectionSnapshot;
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct InteractionRevision {
    cursor: CursorSnapshot,
    selection: SelectionSnapshot,
}

/// Dock the `interaction` module and its cursor and selection scopes, read
/// through `L`.
pub fn register<H: ?Sized + 'static, L: InteractionLens<H>>(
    registry: &mut ProjectionRegistry<H>,
) -> Result<(), ProjectionRegistryError> {
    let module_id = crate::ids::registry_id(ModuleId::new(MODULE_ID))?;
    registry.register_module(
        ModuleDescriptor {
            id: module_id.clone(),
            title: "Interaction".to_owned(),
            description: "Semantic pointer resolution and current UI selections.".to_owned(),
        },
        |host: &H| InteractionRevision {
            cursor: L::cursor(host),
            selection: L::selection(host),
        },
    )?;
    registry.register_scope(
        crate::ids::registry_id(SnapshotScopeId::new(CURSOR_SCOPE_ID))?,
        module_id.clone(),
        SCHEMA_VERSION,
        "Semantic cursor",
        "Resolves the last painted pointer position to pane, axis, bar, flow cell, and drawing meaning.",
        &[
            "observe",
            "observe.attention",
            "observe.market",
            "observe.chart",
            "observe.drawings",
            "observe.orderflow",
        ],
        |host: &H, _context: CaptureContext| L::cursor(host),
    )?;
    registry.register_scope(
        crate::ids::registry_id(SnapshotScopeId::new(SELECTION_SCOPE_ID))?,
        module_id,
        SCHEMA_VERSION,
        "Current selection",
        "Reports the selected drawing and paper-trade row, with unsupported selections stated explicitly.",
        &[
            "observe",
            "observe.attention",
            "observe.drawings",
            "observe.paper",
        ],
        |host: &H, _context: CaptureContext| L::selection(host),
    )
}

#[cfg(test)]
#[path = "interaction_tests.rs"]
mod interaction_tests;
