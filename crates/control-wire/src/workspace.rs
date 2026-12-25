//! Workspace, tab, layout, and focus snapshot.

use quantick_control::annotation::PaneSideDto;
use quantick_control_host::wire::CanvasLayoutDto;

use quantick_control::registry::EffectPersistence;
use quantick_control::wire::{CanonicalDecimal, WireU64};
use quantick_control_host::authority::{Posture, TRANSIENT};

use schemars::JsonSchema;

use crate::command::{CommandId, Invoke};

use quantick_stores::workspaces::WorkspaceColour;
use quantick_stores::workspaces::hex;
use serde::{Deserialize, Serialize};

pub const SCOPE_ID: &str = "workspace.summary";

pub const MODULE_ID: &str = "workspace";

/// A workspace took a colour, and the one that held it took the old one.
pub const WORKSPACE_COLOUR_SET_EVENT_KIND: &str = "workspace.colour_set";

/// The most a workspace-book call answers.
const RESULT_MAX_BYTES: usize = 4096;

/// A transient change to a tab's charts, its answer capped at
/// [`RESULT_MAX_BYTES`].
pub const TAB_CHANGE: Posture = Posture {
    cost: RESULT_MAX_BYTES,
    ..TRANSIENT
};

/// A write to the book, behind the desk's consent
/// ([`DESK_PERMISSIONS`](quantick_control_host::authority::DESK_PERMISSIONS)):
/// it changes what the trader comes back to.
pub const BOOK_WRITE: Posture = Posture {
    persistence: EffectPersistence::Durable,
    ..TAB_CHANGE
};

pub const SCHEMA_VERSION: u32 = 1;

/// The layout calls the scene and a launch name.
pub const BAR_SPEC_CAPABILITY_ID: &str = "layout.pane.set_bar_spec";
pub const TAB_SWITCH_CAPABILITY_ID: &str = "layout.tab.switch";
pub const TAB_CREATE_CAPABILITY_ID: &str = "layout.tab.create";
pub const COLLAPSE_CAPABILITY_ID: &str = "layout.pane.collapse";
pub const EXPAND_CAPABILITY_ID: &str = "layout.pane.expand";
pub const FLOW_COLLAPSE_CAPABILITY_ID: &str = "layout.flow.collapse";
pub const APPLY_PRESET_CAPABILITY_ID: &str = "layout.preset.apply";
pub const MOVE_PANE_CAPABILITY_ID: &str = "layout.pane.move";
/// The desk call a launch names.
pub const DESK_SAVE_CAPABILITY_ID: &str = "desk.save";

/// Which tab a call is about. Omitted means the one the trader is looking at —
/// the same default the chrome's own commands take.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
pub struct TabTarget {
    /// The tab's id, as `observe.workspace` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
}

/// Apply a named arrangement from the layout registry.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ApplyPresetInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// A preset id from the registry — `describe` lists them.
    pub preset_id: String,
}

/// Move one context chart within the stack.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct MovePaneInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The pane's address now. `0` is the flow pane and cannot be moved.
    pub from: WireU64,
    /// Where it should sit.
    pub to: WireU64,
}

/// Which layout tab a call is about: by id, by name, or — omitted — the
/// active one. An id and a name that disagree are refused rather than
/// resolved, because a caller that gave both meant both.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct LayoutTabTarget {
    /// The layout's id, as `observe.workspace` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_id: Option<WireU64>,
    /// The layout's name, as the strip shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Put a layout on one pane.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct SwitchLayoutTabInput {
    #[serde(flatten)]
    pub layout: LayoutTabTarget,
    /// Which tab's pane changes layout. Omitted: the active tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
    /// The pane's address (`0` the flow pane, `1..` the context stack).
    /// Omitted: the focused pane — the pane the strip's own click switches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<WireU64>,
}

/// The layout calls a menu row, a shortcut or the toolbar runs as the
/// trader's hand, by name with the input each decodes.
pub const APPLY_PRESET_COMMAND: CommandId<ApplyPresetInput> =
    CommandId::new(APPLY_PRESET_CAPABILITY_ID);
pub const MOVE_PANE_COMMAND: CommandId<MovePaneInput> = CommandId::new(MOVE_PANE_CAPABILITY_ID);
/// The calls that rearrange the chart on screen, which Home hides.
pub const REARRANGES: [&str; 2] = [APPLY_PRESET_CAPABILITY_ID, MOVE_PANE_CAPABILITY_ID];
pub const TAB_SWITCH_COMMAND: CommandId<SwitchLayoutTabInput> =
    CommandId::new(TAB_SWITCH_CAPABILITY_ID);

/// `layout.preset.apply` of `preset_id` on the active tab.
#[must_use]
pub fn apply_preset(preset_id: &str) -> Invoke {
    let input = ApplyPresetInput {
        target: TabTarget::default(),
        preset_id: preset_id.to_owned(),
    };
    Invoke::new(APPLY_PRESET_COMMAND, &input)
}

/// `layout.pane.move` of the active tab's context chart at `from` to `to`.
#[must_use]
pub fn move_chart(from: usize, to: usize) -> Invoke {
    let input = MovePaneInput {
        target: TabTarget::default(),
        from: WireU64::new(from as u64),
        to: WireU64::new(to as u64),
    };
    Invoke::new(MOVE_PANE_COMMAND, &input)
}

/// `layout.pane.collapse` or `layout.pane.expand` of the active tab's context
/// charts.
#[must_use]
pub fn fold_context(collapse: bool) -> Invoke {
    let id = if collapse {
        COLLAPSE_CAPABILITY_ID
    } else {
        EXPAND_CAPABILITY_ID
    };
    Invoke::new(CommandId::new(id), &TabTarget::default())
}

/// `layout.tab.switch` of the active tab's focused pane to `layout_id`.
#[must_use]
pub fn switch_layout(layout_id: u64) -> Invoke {
    let input = SwitchLayoutTabInput {
        layout: LayoutTabTarget {
            layout_id: Some(WireU64::new(layout_id)),
            name: None,
        },
        ..SwitchLayoutTabInput::default()
    };
    Invoke::new(TAB_SWITCH_COMMAND, &input)
}

/// One layout tab, as the strip lists it.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayoutTabSnapshot {
    pub layout_id: WireU64,
    pub name: String,
    pub active: bool,
    /// How many indicators the layout holds.
    pub indicator_count: WireU64,
}

pub const SPLIT_FRACTION_DECIMAL_PLACES: u32 = 6;

/// What `history_reach_span_minutes` reads as when a snapshot predates it.
///
/// Zero, which no running build ever reports — the setter clamps to at least
/// one minute — so a consumer can tell "this build did not say" from any real
/// span rather than being handed a plausible-looking two hours.
pub fn no_span_reported() -> WireU64 {
    WireU64::new(0)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceSnapshot {
    /// Native presentation order, independent of the retained runtime storage indices below.
    #[serde(default)]
    pub windows: Vec<MarketWindowSnapshot>,
    #[serde(default)]
    pub focused_window_id: Option<WireU64>,
    pub active_tab_index: WireU64,
    pub active_tab_id: WireU64,
    pub timezone_offset_minutes: i32,
    pub timezone_label: String,
    pub save_on_exit: bool,
    /// Whether layout edits are written into the tab's workspace as they are
    /// made (`workspace.autosave.set`). Absent from an older answer: on.
    #[serde(default = "auto_save_default")]
    pub auto_save: bool,
    pub performance_readings_visible: bool,
    /// Whether a feed that folds minutes builds its candle history a week
    /// at a time. A feed serving every interval asks one page at the pane's
    /// own interval either way, so the setting does not reach it.
    pub progressive_venue_history: bool,
    /// How far one press of *load older* reaches, in the v1 vocabulary this
    /// field has always used: `span` (an hours target; its length is
    /// `history_reach_span_minutes`) or `previous-session` (yesterday). A
    /// target that vocabulary has no word for — three or five days back —
    /// reads as the empty string; `history_target` names every target.
    ///
    /// Additive within v1 (contract §4): defaulted rather than required, so a
    /// client holding this schema still validates a summary from an instance
    /// built before the field existed.
    #[serde(default)]
    pub history_reach: String,
    /// What the History button's main click loads, as the token
    /// `feed.history.load` takes: `hours:N` or `sessions:N`. Additive; empty
    /// from a build that predates it.
    #[serde(default)]
    pub history_target: String,
    /// Minutes of *traded* time a press of the `span` reach pulls: the hours
    /// target's own length while `history_reach` reads `span`, otherwise what
    /// a legacy `span` token in a saved workspace or hook would load.
    ///
    /// Beside the reach because the two are one choice: an operator that
    /// can read back `by time` but not how much time cannot tell what the
    /// next press will do.
    ///
    /// `serde(default)` like every optional neighbour: v1 is frozen, and a
    /// snapshot from a build that predates this field must still validate
    /// against the shipped schema. A new *required* key is a breaking change
    /// wearing an additive diff.
    #[serde(default = "no_span_reported")]
    pub history_reach_span_minutes: WireU64,
    /// Whether a run of *load older* requests is in flight on the active tab.
    ///
    /// The setting above says what a press will do; this says whether one is
    /// still doing it. Without it an operator that started a reach has no way
    /// to tell a finished run from a running one except by polling bar counts
    /// and guessing.
    #[serde(default)]
    pub history_reach_running: bool,
    /// Whether a chart cut by trades carries the venue's candles in front of
    /// its bars. Read with each pane's `venue_prefix_present`: this is what
    /// the trader asked for, that is what the pane actually holds.
    #[serde(default)]
    pub venue_lead_in: bool,
    /// Whether opening a recording joins the session day before it, and a
    /// download fetches that day's tape as well.
    ///
    /// Additive within v1 (contract §4). It decides what a replay an operator
    /// is about to open will actually hold, so it has to be readable before
    /// they open one — the bar counts afterwards are too late to plan with.
    #[serde(default)]
    pub replay_day_before: bool,
    pub tabs: Vec<WorkspaceTab>,
    /// The layout strip: every layout, and which is active. Additive.
    #[serde(default)]
    pub layouts: Vec<LayoutTabSnapshot>,
    /// Every workspace and its colour, `Default` first, then by name.
    /// Additive; empty from a build that predates workspace colours.
    #[serde(default)]
    pub workspaces: Vec<WorkspaceColourRow>,
}

/// A workspace's colour as the wire reads it: a preset names itself and its
/// index (`{"preset": "sky", "index": 2, ...}`), a custom colour its hex
/// (`{"custom": "#3A7BD5", ...}`); both give the value painted in each theme.
/// No two workspaces hold identical colours (`workspace.colour.set`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceColourDto {
    /// The preset's name in lower case; absent on a custom colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// The preset's place in the palette, as files store it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u8>,
    /// The custom colour's `#RRGGBB`; absent on a preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
    /// `#RRGGBB` painted in the Light theme.
    pub light: String,
    /// `#RRGGBB` painted in the Dark theme.
    pub dark: String,
}

impl From<WorkspaceColour> for WorkspaceColourDto {
    fn from(colour: WorkspaceColour) -> Self {
        let (preset, index, custom) = match colour {
            WorkspaceColour::Preset(index) => (Some(colour.key()), Some(index), None),
            WorkspaceColour::Custom(rgb) => (None, None, Some(hex(rgb))),
        };
        Self {
            preset,
            index,
            custom,
            light: hex(colour.rgb(false)),
            dark: hex(colour.rgb(true)),
        }
    }
}

/// One workspace's colour.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceColourRow {
    pub name: String,
    pub colour: WorkspaceColourDto,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceTab {
    #[serde(default)]
    pub window_id: Option<WireU64>,
    #[serde(default)]
    pub window_index: Option<WireU64>,
    #[serde(default)]
    pub selected_in_window: bool,
    pub index: WireU64,
    pub tab_id: WireU64,
    pub label: String,
    pub feed_id: String,
    pub symbol: String,
    pub active: bool,
    pub layout: CanvasLayoutDto,
    pub focused_pane: PaneSideDto,
    pub split_fraction: CanonicalDecimal,
    /// Whether the context column is collapsed to its rail. A collapsed chart
    /// is still counted `visible` in `panes`, because it comes back with its
    /// bars and drawings; this is the one field that says it is put away.
    /// The readback for `layout.pane.collapse` and `layout.pane.expand`, and
    /// `#[serde(default)]` so it is an optional, additive field of the v1
    /// payload.
    #[serde(default)]
    pub context_collapsed: bool,
    /// The right-hand chart has a draggable rail instead of its body.
    #[serde(default)]
    pub flow_collapsed: bool,
    pub panes: Vec<WorkspacePane>,
    /// The tab's venue. Additive; empty from a build that predates it.
    #[serde(default)]
    pub venue: String,
    /// The workspace this tab uses. Additive; empty from a build that predates
    /// it.
    #[serde(default)]
    pub workspace: String,
    /// Whether the tab holds edits it has not saved to that workspace.
    #[serde(default)]
    pub modified: bool,
    /// That workspace's colour: the open tab's symbol and the capsule wear
    /// it. Additive.
    #[serde(default)]
    pub workspace_colour: Option<WorkspaceColourDto>,
    /// The canvas model: the preset the docked panes match and every pane's
    /// mode. Additive; absent from a build that predates it.
    #[serde(default)]
    pub canvas: Option<CanvasView>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspacePane {
    pub pane_id: WireU64,
    pub side: PaneSideDto,
    /// The pane's address within its tab — the number `layout.focus` takes.
    pub pane_index: WireU64,
    /// The layout this pane shows, by id in the strip.
    pub layout_id: WireU64,
    pub visible: bool,
    /// A folded pane retains its identity and data behind its rail.
    #[serde(default)]
    pub collapsed: bool,
    pub focused: bool,
}

/// An answer from before `auto_save` reads as the opening default.
const fn auto_save_default() -> bool {
    true
}

/// What a pane is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CanvasPaneKind {
    Time,
    Flow,
}

/// How a pane is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CanvasPaneMode {
    Docked,
    Minimized,
    Maximized,
    Floating,
    OsWindow,
}

/// Which way a docked chart is resized.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CanvasDimension {
    /// Along a split that lays charts left to right.
    Width,
    /// Along a split that lays charts top to bottom.
    Height,
}

/// One pane of the canvas after the call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CanvasPaneDto {
    pub slot: u32,
    pub kind: CanvasPaneKind,
    pub mode: CanvasPaneMode,
    /// A docked chart's share of the nearest split laying charts left to
    /// right, to six places; absent when none holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_share: Option<CanonicalDecimal>,
    /// The same along the nearest split laying them top to bottom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_share: Option<CanonicalDecimal>,
    /// A `minimized` chart a seam drag or a collapse call folded to a rail,
    /// not to its menu strip; absent otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub railed: bool,
}

/// One tab's canvas as the workspace summary reads it: the readback every
/// canvas edit reconciles against.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CanvasView {
    /// The preset the docked panes match; absent for a custom arrangement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<String>,
    /// Every pane, in slot order.
    pub panes: Vec<CanvasPaneDto>,
    /// Where each floating pane stands, in whole points: over the canvas, or
    /// on `monitor` for one in its own window.
    #[serde(default)]
    pub floating: Vec<CanvasPlaceDto>,
    /// Every seam between docked panes, as `canvas.seam.drag` addresses it:
    /// the root split's first, then each child split's, depth first. One
    /// fewer than the docked panes at most; none while a chart is maximized.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seams: Vec<CanvasSeamDto>,
}

/// One seam of the docked tree: what `canvas.seam.drag` takes as `path` and
/// `index`, which way it moves, and the rail beside it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CanvasSeamDto {
    /// The child indices from the root down to the split it divides; empty
    /// for the root split.
    #[schemars(length(max = 8))]
    pub path: Vec<u32>,
    /// It lies after child `index` of that split.
    pub index: u32,
    /// What a drag of it trades: the widths of charts side by side, or the
    /// heights of charts stacked.
    pub dimension: CanvasDimension,
    /// Whether a drag moves it: false beside menu strips up to the split's
    /// end.
    pub resizable: bool,
    /// The first chart of the rail folded right beside it, which dragging
    /// the seam back reopens; absent with no rail there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rail_slot: Option<u32>,
}

/// A floating pane's place, rounded to whole points.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CanvasPlaceDto {
    pub slot: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub const MAX_DESKTOP_COORDINATE: i32 = 1_000_000;
pub const MAX_WINDOW_SIZE: u32 = 32_768;

/// Physical desktop pixels, including negative coordinates on secondary monitors.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhysicalPlacement {
    #[schemars(range(min = -1_000_000, max = 1_000_000))]
    pub x_px: i32,
    #[schemars(range(min = -1_000_000, max = 1_000_000))]
    pub y_px: i32,
    #[schemars(range(min = 1, max = 32768))]
    pub width_px: u32,
    #[schemars(range(min = 1, max = 32768))]
    pub height_px: u32,
}
impl PhysicalPlacement {
    pub fn validate(self) -> Result<Self, quantick_control::error::ControlError> {
        if self.x_px.abs_diff(0) > MAX_DESKTOP_COORDINATE as u32
            || self.y_px.abs_diff(0) > MAX_DESKTOP_COORDINATE as u32
            || !(1..=MAX_WINDOW_SIZE).contains(&self.width_px)
            || !(1..=MAX_WINDOW_SIZE).contains(&self.height_px)
        {
            return Err(quantick_control::error::ControlError::invalid_request(
                "physical placement exceeds the desktop coordinate or size bounds",
            ));
        }
        Ok(self)
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NativeObservation {
    /// Geometry is derived from the OS-fed native viewport, never from an accepted request.
    pub source: String,
    pub outer: Option<PhysicalPlacement>,
    pub inner: Option<PhysicalPlacement>,
    pub pixels_per_point: Option<CanonicalDecimal>,
    pub focused: Option<bool>,
    pub minimized: Option<bool>,
    pub maximized: Option<bool>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MarketWindowSnapshot {
    pub window_id: WireU64,
    #[schemars(length(max = 1024))]
    pub ordered_tab_ids: Vec<WireU64>,
    pub selected_tab_id: WireU64,
    pub omitted_tabs: WireU64,
    /// None until this native viewport has supplied an observation.
    pub observed: Option<NativeObservation>,
}

/// A column pair of the layout picker's grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayoutGroupDto {
    WithFlow,
    Timeframes,
}

/// One cell of the layout picker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LayoutPickerCell {
    /// What `canvas.layout.pick` takes.
    pub preset_id: String,
    /// The one display name: the cell's, the header's and the scene's.
    pub name: String,
    /// The cell's tooltip.
    pub hint: String,
    pub group: LayoutGroupDto,
    /// Its place on the 4 x 4 grid, from the top left.
    pub row: u32,
    pub column: u32,
    /// The canvas draws it.
    pub current: bool,
    /// The workspace saved it.
    pub saved: bool,
}

/// The layout picker of the active tab, as its header and cells say it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LayoutPickerResult {
    /// The picker hangs open below the toolbar's layout button.
    pub open: bool,
    /// The tab's workspace, whose layout this is.
    pub workspace: String,
    /// The header's save state: `Saved: <layout>` or `Not saved · Ctrl+S`.
    pub status: String,
    /// The layout differs from the workspace's save.
    pub unsaved: bool,
    /// The preset the canvas draws; absent for a custom arrangement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_id: Option<String>,
    /// The preset the workspace saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_id: Option<String>,
    /// While a pick confirms: `Changed to <layout>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
    /// While a pick confirms: the preset Ctrl+Z or the header's `was` words
    /// restore, which `canvas.layout.pick` takes too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_id: Option<String>,
    /// Every cell, in catalogue order.
    pub cells: Vec<LayoutPickerCell>,
}
