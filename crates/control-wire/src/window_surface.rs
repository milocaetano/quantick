//! The window's surfaces on the wire: each surface call's id, input, answer
//! and spec, the journal kind its readback reads, and the documents they
//! publish. The acts they run are `quantick-control-handlers`' `window_surface`.

use quantick_control::registry::IdempotencyPolicy;
use quantick_control::wire::WireU64;
use quantick_control_host::authority::{
    DOCK_MODULE_ID, LAYOUT_PERMISSIONS, Posture, REPLAY_MODULE_ID, SCRIPT_MODULE_ID,
    TOOLRAIL_MODULE_ID, TRADE_MODULE_ID, TRANSIENT, WINDOW_MODULE_ID,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, journal};
use crate::script::STRATEGY_NAME_MAX_BYTES;
use crate::windows::WINDOWS;

/// A surface act that changed its surface.
pub const WINDOW_ACTED_EVENT_KIND: &str = "window.surface.acted";

/// Which surface a call moved; the one field of the journal payload.
const EVENT_FIELD: &str = "payload.capability";

const RESULT_MAX_BYTES: usize = 256;

/// A transient call whose answer is capped at [`RESULT_MAX_BYTES`].
const BOUNDED: Posture = Posture {
    cost: RESULT_MAX_BYTES,
    ..TRANSIENT
};

const FLIPS: &str = "A repeat flips the surface again. Retry a dropped answer with the same idempotency key to replay the stored answer; without a key the retry flips it back.";
const SETS: &str = "The call names the state it wants, so a repeat leaves the same surface.";

/// The panel `dock.tab.open` brings up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PanelName {
    Session,
    Trading,
    Trades,
    Strategies,
}

/// The edge the toolbox sits on; the right edge belongs to the price axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolboxEdge {
    Left,
    Top,
    Bottom,
}

/// The ids the table holds, published as the input's choices.
fn window_ids(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let ids: Vec<_> = WINDOWS.iter().map(|window| window.id).collect();
    schemars::json_schema!({"type": "string", "enum": ids})
}

crate::define_capability! {
    call;
    pub const DOCK_TOGGLE_CAPABILITY_ID: &str = "dock.toggle";
    input:
    /// Takes nothing: the surface is the window's own.
    #[derive(Copy, Default)]
    struct SurfaceInput {},
    result:
    /// Whether the act changed the window's surface; `false` says it was already so or had nothing to act on.
    #[derive(Copy, Eq)]
    struct SurfaceResult {
        pub changed: bool,
    },
    spec: DOCK_TOGGLE = {
        module: DOCK_MODULE_ID,
        title: "Show or hide the panels dock",
        description: "Shows the panels dock when hidden and hides it when shown, as the toolbar button and Ctrl+Shift+B do.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(FLIPS),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const TOOLRAIL_VISIBLE_TOGGLE_CAPABILITY_ID: &str = "toolrail.visible.toggle";
    spec: TOOLRAIL_VISIBLE_TOGGLE = {
        module: TOOLRAIL_MODULE_ID,
        title: "Show or hide the toolbox",
        description: "Shows the drawing toolbox when hidden and hides it when shown, as the window menu's Hidden row does.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(FLIPS),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const REPLAY_BROWSER_OPEN_CAPABILITY_ID: &str = "replay.browser.open";
    spec: REPLAY_BROWSER_OPEN = {
        module: REPLAY_MODULE_ID,
        title: "Open the market replay browser",
        description: "Brings up the replay browser, as Ctrl+R does. It starts no replay: the trader picks the file there.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some("Opening the browser twice is the same state."),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const REPLAY_FORMAT_HELP_CAPABILITY_ID: &str = "replay.format_help.open";
    spec: REPLAY_FORMAT_HELP = {
        module: REPLAY_MODULE_ID,
        title: "Read what a replay file has to look like",
        description: "Brings up the replay file format help, as the window menu's Help entry does.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some("Opening the help twice is the same state."),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const REPLAY_CLOSE_CAPABILITY_ID: &str = "replay.close";
    spec: REPLAY_CLOSE = {
        module: REPLAY_MODULE_ID,
        title: "Leave replay and go back to the live tape",
        description: "Closes the replay on the active tab and returns it to its live feed. A tab already live is left alone.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some("Closing twice leaves the tab live."),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const LEGEND_COLLAPSE_CAPABILITY_ID: &str = "indicator.legend.collapse";
    spec: LEGEND_COLLAPSE = {
        module: SCRIPT_MODULE_ID,
        title: "Fold or open the focused pane's indicator legend",
        description: "Folds the focused pane's indicator legend, or opens it back up, as the window menu's legend row does.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(FLIPS),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const DOCK_TAB_OPEN_CAPABILITY_ID: &str = "dock.tab.open";
    input:
    /// Which panel to open; the dock is revealed if it was hidden.
    #[derive(Copy)]
    struct DockTabInput {
        pub panel: PanelName,
    },
    spec: DOCK_TAB_OPEN = {
        module: DOCK_MODULE_ID,
        title: "Open a panel",
        description: "Opens the session, trading, trades or strategies panel and reveals the dock if it was hidden, as the dock's own strip does.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(SETS),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const WINDOW_OPEN_CAPABILITY_ID: &str = "window.open";
    input:
    /// Which window to open: an id of the windows table.
    struct WindowOpenInput {
        #[schemars(schema_with = "window_ids")]
        pub id: String,
    },
    spec: WINDOW_OPEN = {
        module: WINDOW_MODULE_ID,
        title: "Open a window",
        description: "Opens one window by its id, as its window menu row does; the input schema lists the ids. An unknown id is refused and changes nothing.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some("Opening a window twice is the same state."),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const INDICATOR_SETTINGS_CAPABILITY_ID: &str = "indicator.settings.open";
    input:
    /// Which indicator's settings to open: a slot of the focused pane.
    #[derive(Copy)]
    struct IndicatorSettingsInput {
        pub slot: WireU64,
    },
    spec: INDICATOR_SETTINGS = {
        module: SCRIPT_MODULE_ID,
        title: "Open an indicator's settings",
        description: "Opens the settings dialog of one indicator on the focused pane, as the legend row's gear does. A slot the pane does not hold changes nothing.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(SETS),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const LOCK_INPUTS_OPEN_CAPABILITY_ID: &str = "trade.lock.script.inputs.open";
    input:
    /// Which watched lock script's inputs to open.
    struct LockInputsOpenInput {
        /// The name it is watched under.
        #[schemars(length(min = 1, max = STRATEGY_NAME_MAX_BYTES))]
        pub script: String,
    },
    spec: LOCK_INPUTS_OPEN = {
        module: TRADE_MODULE_ID,
        title: "Open a lock script's inputs",
        description: "Opens the form of a watched lock script's inputs, as the gear of its row in the Strategies tab does. It sets nothing: trade.lock.script.inputs.set does. A name nothing is watched under, a lock without inputs, or a form already open on it changes nothing.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(SETS),
        posture: BOUNDED,
    },
}

crate::define_capability! {
    call;
    pub const TOOLRAIL_DOCK_SET_CAPABILITY_ID: &str = "toolrail.dock.set";
    input:
    /// Which edge to seat the toolbox on.
    #[derive(Copy)]
    struct ToolboxDockInput {
        pub edge: ToolboxEdge,
    },
    spec: TOOLRAIL_DOCK_SET = {
        module: TOOLRAIL_MODULE_ID,
        title: "Seat the toolbox on an edge",
        description: "Moves the drawing toolbox to the left, top or bottom edge, as the window menu's Toolbar rows do.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(SETS),
        posture: BOUNDED,
    },
}

const fn readback(capability: &'static str) -> Readback {
    journal(
        capability,
        IdempotencyPolicy::Optional,
        WINDOW_ACTED_EVENT_KIND,
        EVENT_FIELD,
        "an event after the pre-call cursor names the capability",
        &[EVERY_OPTIONAL_TEST],
    )
}

/// How a client reconciles an interrupted call.
pub const READBACKS: &[Readback] = &[
    readback(DOCK_TOGGLE_CAPABILITY_ID).replays(1, Expect::Moves, "{}"),
    readback(TOOLRAIL_VISIBLE_TOGGLE_CAPABILITY_ID).replays(1, Expect::Moves, "{}"),
    readback(REPLAY_BROWSER_OPEN_CAPABILITY_ID).replays(1, Expect::Moves, "{}"),
    readback(REPLAY_FORMAT_HELP_CAPABILITY_ID).replays(1, Expect::Moves, "{}"),
    readback(REPLAY_CLOSE_CAPABILITY_ID).replays(1, Expect::Stays, "{}"),
    readback(LEGEND_COLLAPSE_CAPABILITY_ID).replays(1, Expect::Moves, "{}"),
    readback(DOCK_TAB_OPEN_CAPABILITY_ID).replays(1, Expect::Moves, r#"{"panel": "trades"}"#),
    readback(WINDOW_OPEN_CAPABILITY_ID).replays(1, Expect::Moves, r#"{"id": "discipline"}"#),
    readback(TOOLRAIL_DOCK_SET_CAPABILITY_ID).replays(1, Expect::Moves, r#"{"edge": "top"}"#),
    readback(INDICATOR_SETTINGS_CAPABILITY_ID).replays(1, Expect::Stays, r#"{"slot": "1"}"#),
    readback(LOCK_INPUTS_OPEN_CAPABILITY_ID).replays(1, Expect::Stays, r#"{"script": "x.js"}"#),
];

/// Published schemas of the surface calls.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "window-surface-input-v1.schema.json",
            schema::<SurfaceInput>(),
        ),
        (
            "window-dock-tab-input-v1.schema.json",
            schema::<DockTabInput>(),
        ),
        (
            "window-indicator-settings-input-v1.schema.json",
            schema::<IndicatorSettingsInput>(),
        ),
        (
            "window-lock-inputs-input-v1.schema.json",
            schema::<LockInputsOpenInput>(),
        ),
        (
            "window-toolbox-dock-input-v1.schema.json",
            schema::<ToolboxDockInput>(),
        ),
        (
            "window-surface-result-v1.schema.json",
            schema::<SurfaceResult>(),
        ),
    ]
}
