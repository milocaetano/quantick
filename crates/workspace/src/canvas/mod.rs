//! The workspace canvas as a headless model: which panes a tab draws, how the
//! canvas splits between them, which are folded, maximized or floating, where
//! a dragged pane would land, and what can be added.
//!
//! The window paints from this and wires input into it; it decides nothing
//! here. Every type is plain data with deterministic transitions: no clock, no
//! pixels read off a screen, `BTreeSet`/`Vec` only.
//!
//! - [`presets`]: the layout registry, every entry with its pane tree.
//! - [`tree`]: the split tree and the geometry it resolves to.
//! - [`state`]: one tab's canvas and its transitions.
//! - [`drop`]: the one rule that decides what a drop does.
//! - [`widgets`]: what the add button offers.
//! - [`bands`]: what the window paints a canvas from and compares it by.
//! - [`menu`]: a chart's ⋯ menu, its folded strip and the remove dialog.
//! - [`seams`]: the seams between docked panes and the resize they share.
//! - [`rail`]: the rail a dragged-shut pane folds to, and the drag itself.
//! - [`columns`]: the column painter's folds, focus on a switch and its reach.
//! - [`command`]: one canvas command and the rules that apply it.

pub mod bands;
pub mod columns;
pub mod command;
pub mod drag;
pub mod drop;
pub mod menu;
pub mod metrics;
pub mod presets;
pub mod rail;
pub mod rail_look;
pub mod seams;
pub mod state;
pub mod tree;
pub mod widgets;

pub use bands::{
    LayoutMarks, Seats, Signal, TreeBand, inset_seams, same_layout, seat_drawn, seat_mode,
    seat_slot, shown_seats, signal, slot_seat, tree_bands,
};
pub use columns::{ColumnDrag, ColumnHold, column_drag, revealed};
pub use command::{
    CanvasCommand, Drawn, PRIMARY_MONITOR, confirmed, drop_act, drop_targets, held_by_hook, lifted,
    menu_step, moved, pick_on, placed_pop_out, settled, surface_widget, window_act,
};
pub use drag::{
    DOCK_HINT, DropOutcome, FloatGesture, LIFT_PX, MIN_FLOAT_SIZE, RESIZE_GRIP_PX, ResizeEdges,
    open_panes,
};
pub use drop::{
    Corner, DOCK_EDGE_BAND_PX, DOCK_GUIDE_PX, DockTarget, DropGuides, DropTarget, PARK_CORNER_PX,
    PARK_MARGIN_PX, drop_guides, drop_target, drop_zones, kept_inside, park_rect,
};
pub use menu::{
    AddMenuRefusal, AddRow, PANE_MENU_BUTTON_PX, PaneMenuItem, RemoveAnswer, RemovePrompt,
    SURFACE_UNSERVED, add_menu, menu_hook, pane_menu, remove_prompt, strip_label,
};
pub use metrics::{
    CANVAS_DIVIDER_PX, COLLAPSE_AT_PX, COLLAPSED_HIT_PX, COLLAPSED_PANE_WIDTH_PX, MIN_PANE_WIDTH_PX,
};
pub use presets::{
    LABEL_MAX_CHARS, LAYOUT_PRESETS, LayoutPreset, MAX_CANVAS_PANES, PaneKind, PresetGroup,
    matching_preset, preset,
};
pub use rail::{Hand, SeamDrag};
pub use rail_look::{
    RAIL_CHEVRON_BOX_PX, RAIL_CHEVRON_ROWS, RAIL_CHEVRON_STROKE_PX, RAIL_DASH_PITCH_PX,
    RAIL_DASH_PX, RAIL_DASHES_AFTER_PX, RAIL_EDGE_PX, RAIL_MAX_DASHES, RailHolds, RailInk,
    RailLook, rail_lit, rail_marks,
};
pub use seams::{MIN_TREE_PANE_PX, SeamAddress, SeamRail, TreeSeam, tree_rails, tree_seams};
pub use state::{
    CanvasRefusal, CanvasState, FloatHost, FloatingPane, MINIMIZED_STRIP_PX, PaneMode,
    remove_needs_confirm,
};
pub use tree::{CanvasPoint, CanvasRect, Edge, PaneSlot, PaneTree, SplitAxis};
pub use widgets::{WIDGETS, WidgetSpec, widget};

#[cfg(test)]
mod bands_tests;
#[cfg(test)]
mod columns_tests;
#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod drag_tests;
#[cfg(test)]
mod drop_tests;
#[cfg(test)]
mod guide_tests;
#[cfg(test)]
mod menu_tests;
#[cfg(test)]
mod presets_tests;
#[cfg(test)]
mod rail_look_tests;
#[cfg(test)]
mod rail_tests;
#[cfg(test)]
mod seams_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tree_tests;
