//! The window's surfaces as named calls: the panels dock, the toolbox, the
//! windows of [`quantick_control_wire::windows::WINDOWS`] and the indicator legend.
//! `window.open` opens any window by id; `replay.browser.open` and
//! `replay.format_help.open` are its aliases, kept for their contracts.
//!
//! Each call runs the one [`WindowOwner::act`] the `⋮` menu and its shortcuts
//! run, so a click and a call land on the same method. The toggles flip the
//! surface as the menu row does; their answer says whether it changed. A
//! dropped answer retried with the same idempotency key replays the stored
//! one; retried without a key, a toggle flips again.
//!
//! Rate class: a human or an agent acting on the window. Never per trade.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::window_act::WindowHost;
use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_control::{
    error::ControlError,
    registry::{IdempotencyPolicy, RegistryError},
    wire::WireU64,
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    DESK_MODULE_ID, DOCK_MODULE_ID, LAYOUT_PERMISSIONS, Posture, REPLAY_MODULE_ID,
    SCRIPT_MODULE_ID, Spec, TOOLRAIL_MODULE_ID, TRANSIENT, WINDOW_MODULE_ID,
};
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, journal};
use quantick_control_wire::windows::{self, WINDOWS};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_session::window_act::WindowAct;
use quantick_workspace::dock::DockTab;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const DOCK_TOGGLE_CAPABILITY_ID: &str = "dock.toggle";
pub const DOCK_TAB_OPEN_CAPABILITY_ID: &str = "dock.tab.open";
pub const TOOLRAIL_DOCK_SET_CAPABILITY_ID: &str = "toolrail.dock.set";
pub const TOOLRAIL_VISIBLE_TOGGLE_CAPABILITY_ID: &str = "toolrail.visible.toggle";
pub const REPLAY_BROWSER_OPEN_CAPABILITY_ID: &str = "replay.browser.open";
pub const REPLAY_FORMAT_HELP_CAPABILITY_ID: &str = "replay.format_help.open";
pub const REPLAY_CLOSE_CAPABILITY_ID: &str = "replay.close";
pub const LEGEND_COLLAPSE_CAPABILITY_ID: &str = "indicator.legend.collapse";
pub const INDICATOR_SETTINGS_CAPABILITY_ID: &str = "indicator.settings.open";
pub const WINDOW_OPEN_CAPABILITY_ID: &str = "window.open";

/// A surface act that changed its surface.
pub const WINDOW_ACTED_EVENT_KIND: &str = "window.surface.acted";

/// Which surface a call moved; the one field of the journal payload.
const EVENT_FIELD: &str = "payload.capability";

const RESULT_MAX_BYTES: usize = 256;

/// Takes nothing: the surface is the window's own.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SurfaceInput {}

/// The panel `dock.tab.open` brings up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PanelName {
    Session,
    Trading,
    Trades,
    Strategies,
}

/// Which panel to open; the dock is revealed if it was hidden.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DockTabInput {
    pub panel: PanelName,
}

/// Which indicator's settings to open: a slot of the focused pane.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndicatorSettingsInput {
    pub slot: WireU64,
}

/// Which window to open: an id of the windows table.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WindowOpenInput {
    #[schemars(schema_with = "window_ids")]
    pub id: String,
}

/// The ids the table holds, published as the input's choices.
fn window_ids(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let ids: Vec<_> = WINDOWS.iter().map(|window| window.id).collect();
    schemars::json_schema!({"type": "string", "enum": ids})
}

/// The act `window.open` runs for `id` among `windows`; an unknown id is
/// refused, naming the ones there are.
pub fn open_act(id: &str, windows: &[windows::Window]) -> Result<WindowAct, ControlError> {
    let window = windows::find(id, windows);
    window
        .map(|window| WindowAct::Open(window.id))
        .ok_or_else(|| {
            let known = windows::known_ids(windows);
            ControlError::invalid_request(format!("no window has that id; the windows are {known}"))
        })
}

/// The edge the toolbox sits on; the right edge belongs to the price axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolboxEdge {
    Left,
    Top,
    Bottom,
}

/// Which edge to seat the toolbox on.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolboxDockInput {
    pub edge: ToolboxEdge,
}

/// Whether the act changed the window's surface; `false` says it was already so or had nothing to act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct SurfaceResult {
    pub changed: bool,
}

impl From<PanelName> for DockTab {
    fn from(panel: PanelName) -> Self {
        match panel {
            PanelName::Session => Self::Session,
            PanelName::Trading => Self::Trading,
            PanelName::Trades => Self::Trades,
            PanelName::Strategies => Self::Strategies,
        }
    }
}

impl From<ToolboxEdge> for ToolboxDock {
    fn from(edge: ToolboxEdge) -> Self {
        match edge {
            ToolboxEdge::Left => Self::Left,
            ToolboxEdge::Top => Self::Top,
            ToolboxEdge::Bottom => Self::Bottom,
        }
    }
}

/// A transient call whose answer is capped at [`RESULT_MAX_BYTES`].
const BOUNDED: Posture = Posture {
    cost: RESULT_MAX_BYTES,
    ..TRANSIENT
};

const fn spec(
    module: &'static str,
    id: &'static str,
    title: &'static str,
    description: &'static str,
    stale: &'static str,
) -> CallSpec {
    CallSpec::untraced(Spec {
        id,
        module,
        title,
        description,
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(stale),
        posture: BOUNDED,
        pagination: None,
    })
}

const FLIPS: &str = "A repeat flips the surface again. Retry a dropped answer with the same idempotency key to replay the stored answer; without a key the retry flips it back.";
const SETS: &str = "The call names the state it wants, so a repeat leaves the same surface.";

/// Run one act and journal that it ran.
fn surface<H: WindowHost + ?Sized, A: JournalAccess>(
    host: &mut H,
    cx: &mut CallCx<'_, A>,
    capability: &'static str,
    act: WindowAct,
) -> Result<SurfaceResult, ControlError> {
    let changed = host.surfaces().act(act);
    if changed {
        let payload = json!({ "capability": capability });
        let kind = WINDOW_ACTED_EVENT_KIND;
        cx.access
            .record_event(NewEvent::by(DESK_MODULE_ID, kind, cx.actor, payload));
    }
    Ok(SurfaceResult { changed })
}

/// The calls on [`SurfaceInput`]: one marker per act, by its index in [`PLAIN`].
pub struct Plain<const K: usize>;

/// What a plain call publishes (module, id, title, description, stale-input
/// safety), and the act it runs.
type PlainRow = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    ActFn,
);
type ActFn = fn() -> WindowAct;

const PLAIN: [PlainRow; 6] = [
    (
        DOCK_MODULE_ID,
        DOCK_TOGGLE_CAPABILITY_ID,
        "Show or hide the panels dock",
        "Shows the panels dock when hidden and hides it when shown, as the toolbar button and Ctrl+Shift+B do.",
        FLIPS,
        || WindowAct::ToggleDock,
    ),
    (
        TOOLRAIL_MODULE_ID,
        TOOLRAIL_VISIBLE_TOGGLE_CAPABILITY_ID,
        "Show or hide the toolbox",
        "Shows the drawing toolbox when hidden and hides it when shown, as the window menu's Hidden row does.",
        FLIPS,
        || WindowAct::ToggleToolbox,
    ),
    (
        REPLAY_MODULE_ID,
        REPLAY_BROWSER_OPEN_CAPABILITY_ID,
        "Open the market replay browser",
        "Brings up the replay browser, as Ctrl+R does. It starts no replay: the trader picks the file there.",
        "Opening the browser twice is the same state.",
        || WindowAct::Open(windows::REPLAY_BROWSER),
    ),
    (
        REPLAY_MODULE_ID,
        REPLAY_FORMAT_HELP_CAPABILITY_ID,
        "Read what a replay file has to look like",
        "Brings up the replay file format help, as the window menu's Help entry does.",
        "Opening the help twice is the same state.",
        || WindowAct::Open(windows::REPLAY_FORMAT_HELP),
    ),
    (
        REPLAY_MODULE_ID,
        REPLAY_CLOSE_CAPABILITY_ID,
        "Leave replay and go back to the live tape",
        "Closes the replay on the active tab and returns it to its live feed. A tab already live is left alone.",
        "Closing twice leaves the tab live.",
        || WindowAct::CloseReplay,
    ),
    (
        SCRIPT_MODULE_ID,
        LEGEND_COLLAPSE_CAPABILITY_ID,
        "Fold or open the focused pane's indicator legend",
        "Folds the focused pane's indicator legend, or opens it back up, as the window menu's legend row does.",
        FLIPS,
        || WindowAct::ToggleLegend,
    ),
];

impl<H: WindowHost + ?Sized, const K: usize> Call<H> for Plain<K> {
    type Input = SurfaceInput;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = {
        let (module, id, title, description, stale, _) = PLAIN[K];
        spec(module, id, title, description, stale)
    };

    fn run<A: JournalAccess>(
        _: SurfaceInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        surface(host, cx, PLAIN[K].1, PLAIN[K].5())
    }
}

impl<H: WindowHost + ?Sized> Call<H> for DockTabInput {
    type Input = Self;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = spec(
        DOCK_MODULE_ID,
        DOCK_TAB_OPEN_CAPABILITY_ID,
        "Open a panel",
        "Opens the session, trading, trades or strategies panel and reveals the dock if it was hidden, as the dock's own strip does.",
        SETS,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        let act = WindowAct::OpenDockTab(input.panel.into());
        surface(host, cx, DOCK_TAB_OPEN_CAPABILITY_ID, act)
    }
}

impl<H: WindowHost + ?Sized> Call<H> for WindowOpenInput {
    type Input = Self;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = spec(
        WINDOW_MODULE_ID,
        WINDOW_OPEN_CAPABILITY_ID,
        "Open a window",
        "Opens one window by its id, as its window menu row does; the input schema lists the ids. An unknown id is refused and changes nothing.",
        "Opening a window twice is the same state.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        let act = open_act(&input.id, WINDOWS)?;
        surface(host, cx, WINDOW_OPEN_CAPABILITY_ID, act)
    }
}

impl<H: WindowHost + ?Sized> Call<H> for IndicatorSettingsInput {
    type Input = Self;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = spec(
        SCRIPT_MODULE_ID,
        INDICATOR_SETTINGS_CAPABILITY_ID,
        "Open an indicator's settings",
        "Opens the settings dialog of one indicator on the focused pane, as the legend row's gear does. A slot the pane does not hold changes nothing.",
        SETS,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        let act = WindowAct::OpenIndicatorSettings(input.slot.get());
        surface(host, cx, INDICATOR_SETTINGS_CAPABILITY_ID, act)
    }
}

impl<H: WindowHost + ?Sized> Call<H> for ToolboxDockInput {
    type Input = Self;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = spec(
        TOOLRAIL_MODULE_ID,
        TOOLRAIL_DOCK_SET_CAPABILITY_ID,
        "Seat the toolbox on an edge",
        "Moves the drawing toolbox to the left, top or bottom edge, as the window menu's Toolbar rows do.",
        SETS,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        let act = WindowAct::SetToolboxDock(input.edge.into());
        surface(host, cx, TOOLRAIL_DOCK_SET_CAPABILITY_ID, act)
    }
}

/// Outside the replay trace: these are the trader's view choices.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: WindowHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<Plain<0>, _, _>(registry)?;
    dock_call::<Plain<1>, _, _>(registry)?;
    dock_call::<Plain<2>, _, _>(registry)?;
    dock_call::<Plain<3>, _, _>(registry)?;
    dock_call::<Plain<4>, _, _>(registry)?;
    dock_call::<Plain<5>, _, _>(registry)?;
    dock_call::<DockTabInput, _, _>(registry)?;
    dock_call::<WindowOpenInput, _, _>(registry)?;
    dock_call::<IndicatorSettingsInput, _, _>(registry)?;
    dock_call::<ToolboxDockInput, _, _>(registry)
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
            "window-open-input-v1.schema.json",
            schema::<WindowOpenInput>(),
        ),
        (
            "window-indicator-settings-input-v1.schema.json",
            schema::<IndicatorSettingsInput>(),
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

pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "indicator.legend.collapse",
        title: "Fold the focused chart's indicator legend to its count",
        reach: "the legend's own chevron, window menu, Ctrl+L",
        keys: &[(Source::Hotkey, "LEGEND_SHORTCUT")],
        mapping: Mapping::Capabilities(&["indicator.legend.collapse"]),
    },
    UiBehaviour {
        id: "indicator.settings.open",
        title: "Open an indicator's settings",
        reach: "the legend row's gear, and the indicator picker",
        keys: &[(Source::ToolbarAction, "OpenIndicatorSettings")],
        mapping: Mapping::Capabilities(&["indicator.settings.open"]),
    },
    UiBehaviour {
        id: "window.menu.open",
        title: "Open the window menu",
        reach: "the kebab button on the title strip, F10",
        keys: &[(Source::Hotkey, "WINDOW_MENU_SHORTCUT")],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::UiOnlyByDecision,
            reason: "the menu holds rows, and every row names its own behaviour; an operator calls \
             those directly, and a transient popup is not state worth driving",
        },
    },
    UiBehaviour {
        id: "window.help.open",
        title: "Read a help page: keyboard shortcuts, workspaces, the version",
        reach: "window menu, Help",
        keys: &[
            (Source::MenuEntry, "Keyboard shortcuts…"),
            (Source::MenuEntry, "About workspaces…"),
            (Source::MenuEntry, "About quantick"),
        ],
        mapping: Mapping::Capabilities(&["window.open"]),
    },
    UiBehaviour {
        id: "window.command_palette.open",
        title: "Open the command palette",
        reach: "window menu, disabled until the market palette ships",
        keys: &[(Source::MenuEntry, "Command palette…")],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::UiOnlyByDecision,
            reason: "not built: the row is greyed out and says so, and nothing runs behind it",
        },
    },
    UiBehaviour {
        id: "toolrail.dock.set",
        title: "Park the drawing rail on the left, top or bottom edge",
        reach: "window menu, Panels, and dragging the rail grip",
        keys: &[
            (Source::ToolboxDock, "Left"),
            (Source::ToolboxDock, "Top"),
            (Source::ToolboxDock, "Bottom"),
            (Source::MenuEntry, "Left"),
            (Source::MenuEntry, "Top"),
            (Source::MenuEntry, "Bottom"),
        ],
        mapping: Mapping::Capabilities(&["toolrail.dock.set"]),
    },
    UiBehaviour {
        id: "toolrail.visible.toggle",
        title: "Show or hide the drawing rail",
        reach: "window menu",
        keys: &[(Source::MenuEntry, "Hidden")],
        mapping: Mapping::Capabilities(&["toolrail.visible.toggle"]),
    },
    UiBehaviour {
        id: "dock.tab.open",
        title: "Open a panel — session, trading, trades or strategies",
        reach: "window menu, Panels, the dock's own strip",
        keys: &[
            (Source::DockTab, "session"),
            (Source::DockTab, "trading"),
            (Source::DockTab, "trades"),
            (Source::DockTab, "strategies"),
            (Source::MenuEntry, "L2"),
            (Source::MenuEntry, "Bubbles"),
            (Source::MenuEntry, "Session"),
            (Source::MenuEntry, "Paper trading"),
            (Source::MenuEntry, "Trades"),
            (Source::MenuEntry, "Strategies"),
        ],
        mapping: Mapping::Capabilities(&["dock.tab.open"]),
    },
    UiBehaviour {
        id: "dock.toggle",
        title: "Show or hide the panels dock",
        reach: "toolbar sidebar button, window menu, Ctrl+Shift+B",
        keys: &[
            (Source::ToolbarAction, "ToggleDock"),
            (Source::Hotkey, "DOCK_SHORTCUT"),
            (Source::MenuEntry, "Show panels"),
        ],
        mapping: Mapping::Capabilities(&["dock.toggle"]),
    },
    UiBehaviour {
        id: "replay.browser.open",
        title: "Open the market replay browser",
        reach: "window menu, Ctrl+R",
        keys: &[
            (Source::Hotkey, "REPLAY_SHORTCUT"),
            (Source::MenuEntry, "Market Replay…"),
        ],
        mapping: Mapping::Capabilities(&["replay.browser.open"]),
    },
    UiBehaviour {
        id: "replay.close",
        title: "Leave replay and go back to the live tape",
        reach: "window menu, while a tab is replaying",
        keys: &[(Source::MenuEntry, "Close Replay")],
        mapping: Mapping::Capabilities(&["replay.close"]),
    },
    UiBehaviour {
        id: "replay.format_help.open",
        title: "Read what a replay file has to look like",
        reach: "window menu, Help",
        keys: &[(Source::MenuEntry, "Replay file format…")],
        mapping: Mapping::Capabilities(&["replay.format_help.open"]),
    },
];

#[cfg(test)]
#[path = "window_surface_tests.rs"]
mod window_surface_tests;
