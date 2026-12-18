//! The workspace canvas's capabilities on the wire: the window menu door, the
//! layout catalogue, the per-chart menu (minimize, maximize, restore, remove),
//! the add button, and floating, docking, parking, popping out and returning
//! a chart. One named capability per action, each answering the canvas as it
//! stands afterwards, so a caller reads the effect off the result.
//!
//! Owns each call's id, input, answer and spec, the share precision and seam
//! drag limits, the readback rows and the documents. The model behind them is
//! `quantick_workspace::canvas`; these are its wire words. Slots are the
//! canvas's stable pane ids.

use quantick_control::registry::IdempotencyPolicy;
use quantick_control::wire::CanonicalDecimal;
use quantick_control_host::authority::{
    CANVAS_MODULE_ID, DURABLE, LAYOUT_PERMISSIONS, OBSERVE_PERMISSION_ID, Posture, READ, TRANSIENT,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, snapshot};
use crate::workspace::{CanvasDimension, CanvasPaneDto};

/// The longest seam drag a call takes, in points either way.
pub const MAX_SEAM_TRAVEL_PT: u32 = 100_000;

/// Decimal places a pane's share is written and accepted with: the same as
/// `workspace.summary`'s split fraction, so a sent share reads back as sent.
pub const SHARE_DECIMAL_PLACES: u32 = 6;

/// Nine panes with their modes, the preset id and the flags fit well inside.
const RESULT_MAX_BYTES: usize = 2048;

/// Sixteen cells with their names and hints fit well inside.
const PICKER_MAX_BYTES: usize = 8192;

/// What a stale caller can do to the canvas.
pub const REARRANGE_STALE: Option<&str> = Some(
    "Rearranging a canvas removes no work: a chart taken off the screen keeps its drawings, its indicators and its bars, and comes back with them. A stale caller can only show the wrong charts, which the result it gets back names.",
);

/// A canvas change: the layout tier's, its answer capped at
/// [`RESULT_MAX_BYTES`].
const EDIT: Posture = Posture {
    cost: RESULT_MAX_BYTES,
    ..DURABLE
};

/// A side of the canvas, or of a docked chart, a floating chart docks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CanvasEdge {
    Left,
    Right,
    Top,
    Bottom,
}

/// A canvas corner a floating chart parks in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CanvasCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// A rectangle in canvas points (a monitor's points for an OS window).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CanvasRectDto {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

crate::define_capability! {
    call;
    pub const OPEN_WINDOW_MENU_CAPABILITY_ID: &str = "canvas.window_menu.open";
    input:
    #[derive(Copy, Default)]
    struct WindowMenuInput {},
    result:
    #[derive(Copy, Eq)]
    struct WindowMenuResult {
        /// The window menu is up, hung from the toolbar's list door.
        pub open: bool,
    },
    spec: OPEN_WINDOW_MENU = {
        module: CANVAS_MODULE_ID,
        title: "Open the window menu",
        description: "Opens the window menu below the toolbar's list door, as a click on it does: the same rows as the title bar's menu, its submenus opening rightwards.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some("Opening an open menu leaves it open."),
        posture: Posture {
            cost: RESULT_MAX_BYTES,
            ..TRANSIENT
        },
    },
}

// The layout picker as the toolbar draws it: a read, not an action, so it
// stays out of `CANVAS_CAPABILITY_IDS`.
crate::define_capability! {
    call;
    pub const LAYOUT_PICKER_CAPABILITY_ID: &str = "canvas.layout.picker";
    input:
    #[derive(Copy, Default)]
    struct LayoutPickerInput {},
    spec: LAYOUT_PICKER = {
        module: CANVAS_MODULE_ID,
        title: "Read the layout picker",
        description: "Reads the active tab's layout picker as the toolbar's layout button draws it: the workspace, its save state (Saved: <layout> or Not saved · Ctrl+S), and every cell of the 4 x 4 grid with its preset id, display name, hint, group, row, column and whether the canvas draws it or the workspace saved it. While a pick confirms it also names Changed to <layout> and the preset Ctrl+Z restores. Pick a cell with canvas.layout.pick.",
        permissions: &[OBSERVE_PERMISSION_ID, "observe.workspace"],
        stale_input_safety: None,
        posture: Posture {
            cost: PICKER_MAX_BYTES,
            ..READ
        },
    },
}

crate::define_capability! {
    call;
    pub const PICK_LAYOUT_CAPABILITY_ID: &str = "canvas.layout.pick";
    input:
    struct PickLayoutInput {
        /// A preset id from the layout registry.
        pub preset_id: String,
    },
    result:
    /// The canvas as it stands after a canvas call.
    #[derive(Eq)]
    struct CanvasResult {
        /// Whether the call changed the canvas; a repeat answers false.
        pub changed: bool,
        /// The pane the call acted on, or the one it added.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub slot: Option<u32>,
        /// The preset the docked panes match; absent for a custom arrangement.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub preset_id: Option<String>,
        /// Whether the workspace now differs from its save.
        pub unsaved: bool,
        /// Every pane, in slot order.
        pub panes: Vec<CanvasPaneDto>,
    },
    spec: PICK_LAYOUT = {
        module: CANVAS_MODULE_ID,
        title: "Pick a canvas layout",
        description: "Lays the docked charts out as a preset from the layout catalogue, as a cell of the layout popover does. Charts already docked keep their place where the preset has one of their kind; folds and maximize are cleared; floating charts stay.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const MINIMIZE_CAPABILITY_ID: &str = "canvas.pane.minimize";
    input:
    /// One pane, named by its slot.
    #[derive(Copy)]
    struct PaneInput {
        pub slot: u32,
    },
    spec: MINIMIZE = {
        module: CANVAS_MODULE_ID,
        title: "Minimize a chart",
        description: "Folds a docked chart to a strip at its edge; the other charts take the space. Never asks. The last unfolded chart is refused.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const MAXIMIZE_CAPABILITY_ID: &str = "canvas.pane.maximize";
    spec: MAXIMIZE = {
        module: CANVAS_MODULE_ID,
        title: "Maximize a chart",
        description: "Fills the canvas with one docked chart until canvas.pane.restore, Esc or another maximize.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const RESTORE_CAPABILITY_ID: &str = "canvas.pane.restore";
    spec: RESTORE = {
        module: CANVAS_MODULE_ID,
        title: "Restore a chart",
        description: "Unfolds a minimized chart, or brings a maximized one back to its place.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const REMOVE_CAPABILITY_ID: &str = "canvas.pane.remove";
    input:
    #[derive(Copy)]
    struct RemovePaneInput {
        pub slot: u32,
        /// Required when the saved workspace holds the pane: the trader's dialog
        /// asks first, and so does this call.
        #[serde(default)]
        pub confirm: bool,
    },
    spec: REMOVE = {
        module: CANVAS_MODULE_ID,
        title: "Remove a chart",
        description: "Takes a chart off the canvas. When the saved workspace holds it the call is refused unless confirm is true, as the trader's dialog asks first. Removing the last flow chart lays the rest out as a TIMEFRAMES layout; the last docked chart stays.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const ADD_WIDGET_CAPABILITY_ID: &str = "canvas.widget.add";
    input:
    struct AddWidgetInput {
        /// A widget id from the add menu's registry.
        pub widget_id: String,
    },
    spec: ADD_WIDGET = {
        module: CANVAS_MODULE_ID,
        title: "Add a widget",
        description: "Opens a new chart from the add menu's registry, floating and centred over the canvas. The result's slot names it.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const FLOAT_CAPABILITY_ID: &str = "canvas.pane.float";
    input:
    #[derive(Copy)]
    struct FloatPaneInput {
        pub slot: u32,
        /// Where it floats; absent centres it over the canvas.
        #[serde(default)]
        pub rect: Option<CanvasRectDto>,
    },
    spec: FLOAT = {
        module: CANVAS_MODULE_ID,
        title: "Float a chart",
        description: "Floats a chart over the canvas at rect: a docked chart leaves the layout, a floating one moves.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const DOCK_CAPABILITY_ID: &str = "canvas.pane.dock";
    input:
    /// Where a chart docks: exactly one of `edge`, `beside` with `side`, or
    /// `swap_with`. A floating chart docks there; a docked chart moves there.
    #[derive(Copy)]
    struct DockPaneInput {
        pub slot: u32,
        /// A canvas edge: the chart takes a fair share of the canvas there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub edge: Option<CanvasEdge>,
        /// A docked chart's slot: this chart docks on its `side`. When that
        /// chart's split already lays charts that way, this one joins the split
        /// beside it and every chart in it gives a fair share; otherwise that
        /// chart splits in half with this one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub beside: Option<u32>,
        /// The side of `beside` the chart docks on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub side: Option<CanvasEdge>,
        /// A docked chart's slot: this chart takes its place. A floating chart
        /// leaves it floating where this one stood; two docked charts trade
        /// places, both staying docked.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub swap_with: Option<u32>,
    },
    spec: DOCK = {
        module: CANVAS_MODULE_ID,
        title: "Dock a chart",
        description: "Inserts a floating chart into the layout, as a drop does: at a canvas edge (edge), beside a docked chart (beside with side: it joins that chart's split along that side for a fair share, or that chart splits in half), or in a docked chart's place (swap_with: that chart floats where this one stood over the canvas; a chart in its own window cannot swap). A docked chart named in slot moves there instead, and swapping two docked charts trades their places. Name exactly one. The result names the preset the layout now matches, if any.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const PARK_CAPABILITY_ID: &str = "canvas.pane.park";
    input:
    #[derive(Copy)]
    struct ParkPaneInput {
        pub slot: u32,
        pub corner: CanvasCorner,
    },
    spec: PARK = {
        module: CANVAS_MODULE_ID,
        title: "Park a chart in a corner",
        description: "Snaps a chart floating over the canvas into a corner with a 12 px margin, keeping its size.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const POP_OUT_CAPABILITY_ID: &str = "canvas.pane.pop_out";
    input:
    struct PopOutInput {
        pub slot: u32,
        /// The monitor the window opens on; absent keeps Quantick's.
        #[serde(default)]
        pub monitor: Option<String>,
        /// The window's place on that monitor; absent keeps the pane's size.
        #[serde(default)]
        pub rect: Option<CanvasRectDto>,
    },
    spec: POP_OUT = {
        module: CANVAS_MODULE_ID,
        title: "Open a chart in its own window",
        description: "Moves a chart into its own OS window, as Open in new window does. It keeps its feed and its bars.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const RETURN_CAPABILITY_ID: &str = "canvas.pane.return";
    spec: RETURN = {
        module: CANVAS_MODULE_ID,
        title: "Return a chart to the canvas",
        description: "Brings a chart from its own window back over the canvas, floating and centred.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const RESIZE_CAPABILITY_ID: &str = "canvas.pane.resize";
    input:
    /// Resize a docked chart by giving it a share of the layout around it.
    struct ResizePaneInput {
        pub slot: u32,
        /// `width` resizes it within the nearest split laying charts left to
        /// right, `height` within the nearest laying them top to bottom.
        pub dimension: CanvasDimension,
        /// The share of that split the chart's branch takes, strictly between
        /// 0 and 1, with at most six decimal places. Its neighbour gives or
        /// takes the difference; both keep the minimum a drag keeps.
        pub share: CanonicalDecimal,
    },
    spec: RESIZE = {
        module: CANVAS_MODULE_ID,
        title: "Resize a docked chart",
        description: "Moves the seam between a docked chart and its neighbour, as dragging the divider between them does: the chart's branch takes share (0..1, six places) of the nearest split along dimension, held to the minimum a drag keeps. The result's panes carry each chart's width_share and height_share.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

crate::define_capability! {
    call;
    pub const SEAM_DRAG_CAPABILITY_ID: &str = "canvas.seam.drag";
    input:
    /// Drag one seam of the docked tree, as the hand drags it: pressed, moved
    /// `travel` points along its split, released.
    struct SeamDragInput {
        /// The child indices from the root down to the split the seam divides,
        /// as `workspace.summary` lists each tab's `canvas.seams`; empty for the
        /// root split.
        #[serde(default)]
        #[schemars(length(max = 8))]
        pub path: Vec<u32>,
        /// The seam after child `index` of that split.
        pub index: u32,
        /// Points along the split, a decimal string of at most six places and
        /// at most [`quantick_control_wire::canvas::MAX_SEAM_TRAVEL_PT`] either way: positive moves the seam
        /// right or down. Within the collapse threshold of the pair's edge that
        /// side folds to its rail; dragged from a rail back past it, it reopens.
        pub travel: CanonicalDecimal,
    },
    spec: SEAM_DRAG = {
        module: CANVAS_MODULE_ID,
        title: "Drag a seam between docked charts",
        description: "Runs the hand's seam drag: the seam after child index of the split at path (workspace.summary lists each tab's canvas.seams with both) moves travel points; within the collapse threshold of the pair's edge that side folds to its rail (the result's panes read railed), and travel back past it from a rail reopens it. slot names the first chart that folded or reopened. Refused with canvas.no_seam while a chart is maximized or the seam does not exist.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: REARRANGE_STALE,
        posture: EDIT,
    },
}

/// Every canvas capability, in the order the parent feature lists the actions.
pub const CANVAS_CAPABILITY_IDS: &[&str] = &[
    OPEN_WINDOW_MENU_CAPABILITY_ID,
    PICK_LAYOUT_CAPABILITY_ID,
    MINIMIZE_CAPABILITY_ID,
    MAXIMIZE_CAPABILITY_ID,
    RESTORE_CAPABILITY_ID,
    REMOVE_CAPABILITY_ID,
    ADD_WIDGET_CAPABILITY_ID,
    FLOAT_CAPABILITY_ID,
    DOCK_CAPABILITY_ID,
    PARK_CAPABILITY_ID,
    POP_OUT_CAPABILITY_ID,
    RETURN_CAPABILITY_ID,
    RESIZE_CAPABILITY_ID,
    SEAM_DRAG_CAPABILITY_ID,
];

/// How a client reconciles an interrupted canvas call: the window menu reads
/// back as the list door's scene control, every canvas edit as the tab's
/// `canvas` in the workspace summary.
pub const READBACKS: &[Readback] = &[
    snapshot(
        OPEN_WINDOW_MENU_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::scene::CONTROLS_SCOPE_ID,
        "controls[].selected",
        "the toolbar.window_menu control is listed and selected",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays(1, Expect::Moves, "{}"),
    edit(
        PICK_LAYOUT_CAPABILITY_ID,
        "the tab's canvas names the picked preset",
    )
    .replays_stateful(),
    edit(MINIMIZE_CAPABILITY_ID, "the pane reads minimized").replays_stateful(),
    edit(MAXIMIZE_CAPABILITY_ID, "the pane reads maximized").replays_stateful(),
    edit(RESTORE_CAPABILITY_ID, "the pane reads docked").replays_stateful(),
    edit(REMOVE_CAPABILITY_ID, "the pane is no longer listed").replays_stateful(),
    edit(ADD_WIDGET_CAPABILITY_ID, "a new floating pane is listed").replays_stateful(),
    edit(FLOAT_CAPABILITY_ID, "the pane reads floating").replays_stateful(),
    edit(DOCK_CAPABILITY_ID, "the pane reads docked").replays_stateful(),
    edit(
        PARK_CAPABILITY_ID,
        "the pane still reads floating; its place moved",
    )
    .replays_stateful(),
    edit(POP_OUT_CAPABILITY_ID, "the pane reads os_window").replays_stateful(),
    edit(RETURN_CAPABILITY_ID, "the pane reads floating").replays_stateful(),
    edit(
        RESIZE_CAPABILITY_ID,
        "the pane's width_share or height_share reads the applied share",
    )
    .replays_stateful(),
    edit(
        SEAM_DRAG_CAPABILITY_ID,
        "the folded side reads railed, or the reopened side no longer does",
    )
    .replays_stateful(),
];

const fn edit(capability: &'static str, applied: &'static str) -> Readback {
    snapshot(
        capability,
        IdempotencyPolicy::Optional,
        crate::workspace::SCOPE_ID,
        "tabs[].canvas",
        applied,
        &[EVERY_OPTIONAL_TEST],
    )
}

/// Published schemas of the canvas capabilities.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "canvas-window-menu-input-v1.schema.json",
            schema::<WindowMenuInput>(),
        ),
        (
            "canvas-window-menu-result-v1.schema.json",
            schema::<WindowMenuResult>(),
        ),
        (
            "canvas-pick-layout-input-v1.schema.json",
            schema::<PickLayoutInput>(),
        ),
        ("canvas-pane-input-v1.schema.json", schema::<PaneInput>()),
        (
            "canvas-remove-input-v1.schema.json",
            schema::<RemovePaneInput>(),
        ),
        (
            "canvas-add-widget-input-v1.schema.json",
            schema::<AddWidgetInput>(),
        ),
        (
            "canvas-float-input-v1.schema.json",
            schema::<FloatPaneInput>(),
        ),
        (
            "canvas-dock-input-v1.schema.json",
            schema::<DockPaneInput>(),
        ),
        (
            "canvas-park-input-v1.schema.json",
            schema::<ParkPaneInput>(),
        ),
        (
            "canvas-pop-out-input-v1.schema.json",
            schema::<PopOutInput>(),
        ),
        (
            "canvas-resize-input-v1.schema.json",
            schema::<ResizePaneInput>(),
        ),
        ("canvas-result-v1.schema.json", schema::<CanvasResult>()),
    ]
}
