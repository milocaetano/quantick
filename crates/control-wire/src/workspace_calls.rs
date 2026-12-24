//! The workspace book's names and wire shapes: the capability IDs, the
//! journal kinds and refusal codes a caller branches on, each call's input
//! and answer, and the documents they publish.

use quantick_control::schema::schema_document;
use quantick_control::wire::WireU64;
use quantick_control_host::authority::{
    DESK_PERMISSIONS, LAYOUT_PERMISSIONS, OBSERVE_PERMISSION_ID, READ, TAB_MODULE_ID,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::workspace::{BOOK_WRITE, MODULE_ID, TAB_CHANGE, WorkspaceColourDto};

/// A read an observer granted `observe.workspace` may make.
const READS: &[&str] = &[OBSERVE_PERMISSION_ID, "observe.workspace"];

/// A tab moved to another workspace.
pub const TAB_WORKSPACE_SET_EVENT_KIND: &str = "workspace.tab_set";
/// A recipe reached the disk, by Save to or Save as.
pub const WORKSPACE_SAVED_EVENT_KIND: &str = "workspace.saved";
/// A new, empty workspace reached the disk and a tab moved onto it.
pub const WORKSPACE_CREATED_EVENT_KIND: &str = "workspace.created";
/// A tab's edits were dropped.
pub const WORKSPACE_REVERTED_EVENT_KIND: &str = "workspace.reverted";
/// The edits a revert dropped came back.
pub const WORKSPACE_REVERT_UNDONE_EVENT_KIND: &str = "workspace.revert_undone";
/// A new name reached the disk.
pub const WORKSPACE_RENAMED_EVENT_KIND: &str = "workspace.renamed";
/// A deletion reached the disk.
pub const WORKSPACE_DELETED_EVENT_KIND: &str = "workspace.deleted";
/// Journaled when autosave turns on or off.
pub const WORKSPACE_AUTOSAVE_SET_EVENT_KIND: &str = "workspace.autosave_set";
pub use crate::workspace::WORKSPACE_COLOUR_SET_EVENT_KIND;
/// Journaled when `tab.close` closes a tab.
pub const TAB_CLOSED_EVENT_KIND: &str = "workspace.tab_closed";
/// `tab.close` without `save` on a tab holding edits, autosave off: nothing
/// closes, and `details` names the workspace, the followers and the changes.
pub const UNSAVED_EDITS_CODE: &str = "workspace.unsaved_edits";
/// The last tab of the window cannot close.
pub const LAST_TAB_CODE: &str = "workspace.last_tab";
/// Something is open at the broker on the tab's asset: closing it would lose
/// sight of it.
pub const BROKER_HOLDS_CODE: &str = "workspace.broker_holds";

/// The `details.code` of a write that did not reach the disk.
pub const WRITE_FAILED_CODE: &str = "workspace.write_failed";
/// The `details.code` of a call naming a tab whose charts are still being
/// built: `control.capability_unavailable`, retryable, nothing changed.
pub const TAB_NOT_READY_CODE: &str = "workspace.tab_not_ready";

/// What a switch does with the edits it would drop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchEdits {
    /// Switch and let them go.
    Discard,
}

/// One workspace and the tabs using it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct WorkspaceEntry {
    pub name: String,
    /// One line: the panes, each context pane's interval and the indicator
    /// count, e.g. `Time 1m · Flow · 3 ind`.
    pub summary: String,
    pub tabs: Vec<WireU64>,
    /// Its colour. Additive: absent from a build that predates colours.
    #[serde(default)]
    pub colour: Option<WorkspaceColourDto>,
}

crate::define_capability! {
    call;
    pub const TAB_WORKSPACE_SET_CAPABILITY_ID: &str = "tab.workspace.set";
    input:
    /// Put a tab on a workspace.
    struct TabWorkspaceSetInput {
        /// The tab. Left out, the one on screen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub tab_id: Option<WireU64>,
        pub name: String,
        /// What becomes of unsaved edits the switch would drop. Left out, such a
        /// switch refuses with `workspace.unsaved_edits` and changes nothing; to
        /// keep them, `workspace.save_to` writes them first, behind the desk's
        /// consent this call does not ask for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub edits: Option<SwitchEdits>,
    },
    result:
    /// The tab, and whether unsaved edits were dropped by the switch.
    #[derive(Eq)]
    struct TabWorkspaceSetResult {
        pub tab_id: WireU64,
        pub workspace: String,
        /// `false` for a repeat, which keeps any edits.
        pub changed: bool,
        pub dropped_edits: bool,
    },
    spec: TAB_WORKSPACE_SET = {
        module: TAB_MODULE_ID,
        title: "Put a tab on a workspace",
        description: "Switches one tab to a saved workspace: its charts, each chart's bar rule, indicators, layers and footprint style, as the workspace saved them; a rule or style it does not name stays the tab's. Drawings, anchored studies and the paper position stay with the market. A switch that would drop unsaved edits refuses with workspace.unsaved_edits, naming the workspace, the target, the tabs a save also changes and what changed, and changes nothing; edits discard drops them (dropped_edits true), and workspace.save_to first keeps them. Discover names with workspace.list.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "The call names the workspace it wants, so a repeat leaves the tab there, keeps any edits made since and answers changed false.",
        ),
        posture: TAB_CHANGE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_SAVE_TO_CAPABILITY_ID: &str = "workspace.save_to";
    input:
    /// A call about one tab's copy.
    #[derive(Copy, Default)]
    struct WorkspaceTabInput {
        /// The tab. Left out, the one on screen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub tab_id: Option<WireU64>,
    },
    result:
    /// What a save did.
    #[derive(Eq)]
    struct WorkspaceSaveResult {
        pub workspace: String,
        /// `false` for a repeat, which writes nothing.
        pub changed: bool,
        /// The other tabs whose charts followed the new recipe. A tab with edits
        /// of its own keeps them and is not listed.
        pub tabs_changed: Vec<WireU64>,
    },
    spec: WORKSPACE_SAVE_TO = {
        module: MODULE_ID,
        title: "Save a tab's edits to its workspace",
        description: "Writes the tab's edits into the workspace it uses and answers the other tabs that changed: the ones on that workspace without edits of their own. A tab with edits keeps them. Default refuses overwrite. Use workspace.save_as to keep its edits. Save also commits layout configuration (selection, count, names, pane geometry and timeframes). Drawing autosave and its saved snapshot are independent; Save never writes paused drawings.",
        permissions: DESK_PERMISSIONS,
        stale_input_safety: Some(
            "A repeat finds no edits, writes nothing and answers changed false.",
        ),
        posture: BOOK_WRITE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_REVERT_CAPABILITY_ID: &str = "workspace.revert";
    result:
    /// What a revert, or its undo, did.
    #[derive(Eq)]
    struct WorkspaceRevertResult {
        pub tab_id: WireU64,
        pub workspace: String,
        pub changed: bool,
    },
    spec: WORKSPACE_REVERT = {
        module: MODULE_ID,
        title: "Discard a tab's unsaved layout edits",
        description: "Puts the tab back on its workspace as saved: pane sizes, each chart's bar rule, chart type, indicators and layers; a bar rule the workspace does not name goes back to the one the tab opened with. Drawings, orders and other tabs are not touched, and nothing is written. The dropped edits are held for workspace.revert.undo until the workspace is saved or the tab switches workspace; each revert replaces the last. A tab without unsaved edits answers changed false.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "A repeat finds no edits and answers changed false; the held edits stay.",
        ),
        posture: TAB_CHANGE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_REVERT_UNDO_CAPABILITY_ID: &str = "workspace.revert.undo";
    spec: WORKSPACE_REVERT_UNDO = {
        module: MODULE_ID,
        title: "Bring back the edits a revert dropped",
        description: "Puts back the unsaved edits the tab's last workspace.revert dropped, unsaved again. Answers changed false when there are none: nothing reverted, the workspace saved or the tab switched since, or the tab holds edits of its own since, which a revert drops first.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "The held edits are taken once: a repeat answers changed false.",
        ),
        posture: TAB_CHANGE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_SAVE_AS_CAPABILITY_ID: &str = "workspace.save_as";
    input:
    /// Make a new workspace of a tab's copy.
    struct WorkspaceSaveAsInput {
        /// The tab. Left out, the one on screen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub tab_id: Option<WireU64>,
        pub name: String,
        /// A preset's name or `#RRGGBB`. Left out, the next free colour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub colour: Option<String>,
    },
    spec: WORKSPACE_SAVE_AS = {
        module: MODULE_ID,
        title: "Save a tab as a new workspace",
        description: "Makes a workspace of what the tab shows and puts the tab on it, in colour (a preset's name or #RRGGBB; left out, the next free colour). No other tab changes. An empty or taken name is refused with the reason; a colour another workspace holds is refused with workspace.colour_taken, never swapped on create; one that is neither with workspace.colour_invalid. The Save as new workspace dialog's Save; open it with workspace.dialog.open. Layout configuration is committed independently of drawings; paused drawings remain paused.",
        permissions: DESK_PERMISSIONS,
        stale_input_safety: Some(
            "A repeat from the tab that made the name writes nothing and answers changed false.",
        ),
        posture: BOOK_WRITE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_NEW_CAPABILITY_ID: &str = "workspace.new";
    input:
    /// Make a new, empty workspace and put a tab on it.
    #[schemars(extend("x-idempotency-key-unless-named-by" = "name"))]
    struct WorkspaceNewInput {
        /// The tab. Left out, the one on screen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub tab_id: Option<WireU64>,
        /// Omitted or blank chooses the next Workspace N.
        #[serde(default)]
        pub name: String,
        /// A preset's name or `#RRGGBB`. Left out, the next free colour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub colour: Option<String>,
        /// Initial interval on every chart; omitted uses the current time interval or 5m.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub timeframe_ms: Option<WireU64>,
        /// Number of timeframe charts, from the registered 1-8 chart presets.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub charts: Option<usize>,
    },
    result:
    /// The new workspace as stored, and whether the tab's edits were dropped.
    #[derive(Eq)]
    struct WorkspaceNewResult {
        pub tab_id: WireU64,
        pub workspace: String,
        pub dropped_edits: bool,
    },
    spec: WORKSPACE_NEW = {
        module: MODULE_ID,
        title: "Make a new, empty workspace for a tab",
        description: "Creates a clean workspace with charts (1-8, default 1) and timeframe_ms (current time interval, otherwise 5m), on a generic Layout N. All charts use the chosen interval. Existing workspace edits are parked and restored when revisiting it; dropped_edits is false. Other tabs and market-owned drawings are preserved. An omitted or blank name requires an idempotency key and chooses Workspace N. An explicit name must be unique. Colour is a preset or #RRGGBB; omitted selects the next free color, and a held color is refused without swapping. Invalid choices are refused before mutation. The New workspace form's Create action; open and preview it with workspace.dialog.open.",
        permissions: DESK_PERMISSIONS,
        stale_input_safety: Some(
            "Repeat the same payload and key to replay the original result. An explicit name also permits an unkeyed request; repeating it refuses with workspace.name_taken.",
        ),
        posture: BOOK_WRITE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_AUTOSAVE_SET_CAPABILITY_ID: &str = "workspace.autosave.set";
    input:
    /// Turn "auto save layout changes" on or off.
    #[derive(Copy)]
    struct WorkspaceAutosaveInput {
        pub on: bool,
    },
    result:
    /// The setting as it now stands, and the saves turning it on made at once.
    #[derive(Eq)]
    struct WorkspaceAutosaveResult {
        pub auto_save: bool,
        /// `false` for a repeat, which writes nothing.
        pub changed: bool,
        /// One per tab that held edits when autosave turned on.
        pub saved: Vec<WorkspaceSaveResult>,
    },
    spec: WORKSPACE_AUTOSAVE_SET = {
        module: MODULE_ID,
        title: "Turn auto save layout changes on or off",
        description: "On, every layout edit on a tab is written into its workspace a second after it stops, and the clean tabs on that workspace follow; a tab reads as modified only while its copy is not in its workspace: a write that failed (retried each quiet second until another tab saves that workspace), a second tab on that workspace holding edits (one copy is written: of every tab there holding edits, the active tab's, else the lowest id's), or a copy a restart brought back differing. Such a tab holds its edits as with autosave off: autosave never writes it, and closing it, switching it or exiting asks. Off, a tab holds its edits, marked, until workspace.save_to, and closing it asks. Turning it on saves every tab holding edits at once, one per workspace (never one marked as above), and answers each save; when one fails the setting stays on, the setting and the saves that landed are journaled, and the call refuses with workspace.write_failed whose details name auto_save and the workspaces saved. The desk keeps the choice; the workspace snapshot reads it as auto_save. This choice controls workspace configuration only; drawing writes are controlled independently by chart.drawings.autosave.set.",
        permissions: DESK_PERMISSIONS,
        stale_input_safety: Some(
            "The call names the state it wants, so a repeat answers changed false and writes only a save still owed, as after a failure.",
        ),
        posture: BOOK_WRITE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_RENAME_CAPABILITY_ID: &str = "workspace.rename";
    input:
    /// Rename a workspace.
    struct WorkspaceRenameInput {
        pub name: String,
        pub to: String,
    },
    result:
    /// The name in force.
    #[derive(Eq)]
    struct WorkspaceRenameResult {
        pub workspace: String,
        /// `false` when the name already read so.
        pub changed: bool,
    },
    spec: WORKSPACE_RENAME = {
        module: MODULE_ID,
        title: "Rename a workspace",
        description: "Renames a workspace; the tabs on it follow. Default cannot be renamed, and an empty or taken name is refused with the reason.",
        permissions: DESK_PERMISSIONS,
        stale_input_safety: Some(
            "Naming the name it already has writes nothing and answers changed false.",
        ),
        posture: BOOK_WRITE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_COLOUR_SET_CAPABILITY_ID: &str = "workspace.colour.set";
    input:
    /// Give a workspace a colour: a preset's name or a custom `#RRGGBB`.
    struct WorkspaceColourSetInput {
        pub name: String,
        /// A preset's name in any case (`sky`, `slate`, ...) or `#RRGGBB`.
        pub colour: String,
        /// Take a colour another workspace holds, giving it this one's own.
        #[serde(default)]
        pub swap: bool,
    },
    result:
    /// The colour the workspace now holds, and the workspace it swapped with.
    #[derive(Eq)]
    struct WorkspaceColourSetResult {
        pub workspace: String,
        pub colour: WorkspaceColourDto,
        /// `false` when the workspace already held it: nothing is written.
        pub changed: bool,
        /// The workspace that held the colour, with `swap`.
        pub swapped_with: Option<String>,
        /// The colour `swapped_with` holds now: the one the workspace gave up.
        #[serde(default)]
        pub holder_colour: Option<WorkspaceColourDto>,
        /// What the colour warns; none blocks. Additive.
        #[serde(default)]
        pub warnings: Vec<crate::workspace_colour::ColourWarningDto>,
    },
    spec: WORKSPACE_COLOUR_SET = {
        module: MODULE_ID,
        title: "Give a workspace a colour",
        description: "Gives a workspace a colour: one of the sixteen presets by name (cobalt, orchid, sky, violet, slate, fuchsia, petrol, lavender, ultramarine, mauve, denim, grape, ink, plum, ice, blossom) or a custom #RRGGBB. The open tab paints its symbol in it, the capsule its tint, border and left bar, and the workspace menu its row's and header's slot. No two workspaces hold identical colours (the same value in either theme): a colour another workspace holds is refused with workspace.colour_taken, its details listing the holders in owners and, for a single holder, the colour it would get in owner_would_get. With swap true a single holder takes this workspace's old colour, named in swapped_with and holder_colour; two or more holders, or a swap that would give the holder a colour a third workspace matches, are refused even with swap. A new workspace takes the next free colour and a deleted one frees its own. Read the colours with workspace.list or on each tab of workspace.summary. The answer's warnings list what the colour warns, none of which blocks: kind close (hard to tell from the named workspace's colour), near_buy, near_sell, or low_contrast (lost on the named theme's tab strip, dark or light). An applied custom colour becomes the palette's last custom colour (workspace.colour.palette). A name no workspace has is refused with workspace.unknown, a colour that is neither a preset nor #RRGGBB with workspace.colour_invalid.",
        permissions: DESK_PERMISSIONS,
        stale_input_safety: Some(
            "Default is protected against direct changes and swaps. The call names the colour it wants, so a repeat answers changed false and writes nothing.",
        ),
        posture: BOOK_WRITE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_LIST_CAPABILITY_ID: &str = "workspace.list";
    input:
    /// Takes nothing: every workspace is listed.
    #[derive(Copy, Default)]
    struct WorkspaceListInput {},
    result:
    /// Every workspace, `Default` first, then by name.
    #[derive(Eq)]
    struct WorkspaceListResult {
        pub workspaces: Vec<WorkspaceEntry>,
    },
    spec: WORKSPACE_LIST = {
        module: MODULE_ID,
        title: "List the workspaces",
        description: "Lists every saved workspace with a one-line summary (panes, intervals, indicator count), its colour and the open tabs using it, The immutable factory Default comes first. Which workspace a tab uses and whether it holds edits is also on each tab in workspace.summary.",
        permissions: READS,
        stale_input_safety: None,
        posture: READ,
    },
}

crate::define_capability! {
    call;
    pub const TAB_CLOSE_CAPABILITY_ID: &str = "tab.close";
    input:
    /// Close a market tab.
    #[derive(Copy, Default)]
    struct TabCloseInput {
        /// The tab. Left out, the one on screen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub tab_id: Option<WireU64>,
        /// What to do with held edits: `true` saves them to the workspace first,
        /// `false` drops them. Left out on a tab holding edits, nothing closes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub save: Option<bool>,
    },
    result:
    /// The tab that closed, and the save made first when asked.
    #[derive(Eq)]
    struct TabCloseResult {
        pub tab_id: WireU64,
        pub saved: Option<WorkspaceSaveResult>,
    },
    spec: TAB_CLOSE = {
        module: TAB_MODULE_ID,
        title: "Close a market tab",
        description: "Closes one tab. With autosave on an edit on its way is written first and it closes at once; a tab whose copy autosave did not write (marked) asks as held edits do. With autosave off and edits held, a call without save refuses with workspace.unsaved_edits, naming the workspace, the tabs a save also changes and what changed, and closes nothing; save true writes the edits first, save false drops them. The window's last tab refuses with workspace.last_tab before anything is saved or written, and so does a tab whose asset has a position or an order open at the broker, or one that may be, with workspace.broker_holds.",
        permissions: DESK_PERMISSIONS,
        stale_input_safety: Some(
            "A closed tab is gone, so a repeat names an unknown tab and is refused with workspace.unknown_tab; nothing else closes.",
        ),
        posture: BOOK_WRITE,
    },
}

crate::define_capability! {
    call;
    pub const WORKSPACE_DELETE_CAPABILITY_ID: &str = "workspace.delete";
    input:
    /// Delete a workspace.
    struct WorkspaceDeleteInput {
        pub name: String,
    },
    result:
    /// What a delete did.
    #[derive(Eq)]
    struct WorkspaceDeleteResult {
        /// Always `true`: a name no workspace has is refused with `workspace.unknown`.
        pub changed: bool,
        /// Every tab moved to `Default`.
        pub moved: Vec<WireU64>,
        /// The moved tabs that kept their edits, marked `Default •`.
        pub kept_edits: Vec<WireU64>,
        /// Until when `workspace.delete.undo` takes it back. Additive.
        #[serde(default)]
        pub undo_until_unix_ms: Option<i64>,
    },
    spec: WORKSPACE_DELETE = {
        module: MODULE_ID,
        title: "Delete a workspace",
        description: "Deletes a workspace and moves the tabs on it to Default. A tab with unsaved edits keeps them, marked Default •. Default cannot be deleted. For 10 seconds, until the answer's undo_until_unix_ms, workspace.delete.undo brings it back with its recipe, colour and tabs, as Manage workspaces' Undo does.",
        permissions: DESK_PERMISSIONS,
        stale_input_safety: Some(
            "A repeat finds no such workspace and is refused with workspace.unknown; nothing is written.",
        ),
        posture: BOOK_WRITE,
    },
}

/// Published schemas of the workspace book.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    vec![
        schema_document::<WorkspaceTabInput>("workspace-tab-input-v1.schema.json"),
        schema_document::<WorkspaceSaveResult>("workspace-save-result-v1.schema.json"),
        schema_document::<WorkspaceRevertResult>("workspace-revert-result-v1.schema.json"),
        schema_document::<WorkspaceAutosaveInput>("workspace-autosave-input-v1.schema.json"),
        schema_document::<WorkspaceAutosaveResult>("workspace-autosave-result-v1.schema.json"),
    ]
}

#[cfg(test)]
#[path = "workspace_calls_tests.rs"]
mod workspace_calls_tests;
