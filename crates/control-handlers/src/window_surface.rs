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
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{DESK_MODULE_ID, Spec};
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::window_surface::{
    DOCK_TAB_OPEN, DOCK_TOGGLE, DockTabInput, INDICATOR_SETTINGS, IndicatorSettingsInput,
    LEGEND_COLLAPSE, PanelName, REPLAY_BROWSER_OPEN, REPLAY_CLOSE, REPLAY_FORMAT_HELP,
    SurfaceInput, SurfaceResult, TOOLRAIL_DOCK_SET, TOOLRAIL_VISIBLE_TOGGLE, ToolboxDockInput,
    ToolboxEdge, WINDOW_ACTED_EVENT_KIND, WINDOW_OPEN, WindowOpenInput,
};
use quantick_control_wire::windows::{self, WINDOWS};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_session::window_act::WindowAct;
use quantick_workspace::dock::DockTab;
use serde_json::json;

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

/// The dock tab `panel` names.
fn dock_tab(panel: PanelName) -> DockTab {
    match panel {
        PanelName::Session => DockTab::Session,
        PanelName::Trading => DockTab::Trading,
        PanelName::Trades => DockTab::Trades,
        PanelName::Strategies => DockTab::Strategies,
    }
}

/// The toolbox seat `edge` names.
fn toolbox_dock(edge: ToolboxEdge) -> ToolboxDock {
    match edge {
        ToolboxEdge::Left => ToolboxDock::Left,
        ToolboxEdge::Top => ToolboxDock::Top,
        ToolboxEdge::Bottom => ToolboxDock::Bottom,
    }
}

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

type ActFn = fn() -> WindowAct;

/// What a plain call publishes, and the act it runs.
const PLAIN: [(Spec, ActFn); 6] = [
    (DOCK_TOGGLE, || WindowAct::ToggleDock),
    (TOOLRAIL_VISIBLE_TOGGLE, || WindowAct::ToggleToolbox),
    (REPLAY_BROWSER_OPEN, || {
        WindowAct::Open(windows::REPLAY_BROWSER)
    }),
    (REPLAY_FORMAT_HELP, || {
        WindowAct::Open(windows::REPLAY_FORMAT_HELP)
    }),
    (REPLAY_CLOSE, || WindowAct::CloseReplay),
    (LEGEND_COLLAPSE, || WindowAct::ToggleLegend),
];

impl<H: WindowHost + ?Sized, const K: usize> Call<H> for Plain<K> {
    type Input = SurfaceInput;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = CallSpec::untraced(PLAIN[K].0);

    fn run<A: JournalAccess>(
        _: SurfaceInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        surface(host, cx, PLAIN[K].0.id, PLAIN[K].1())
    }
}

impl<H: WindowHost + ?Sized> Call<H> for DockTabInput {
    type Input = Self;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = CallSpec::untraced(DOCK_TAB_OPEN);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        let act = WindowAct::OpenDockTab(dock_tab(input.panel));
        surface(host, cx, DOCK_TAB_OPEN.id, act)
    }
}

impl<H: WindowHost + ?Sized> Call<H> for WindowOpenInput {
    type Input = Self;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = CallSpec::untraced(WINDOW_OPEN);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        let act = open_act(&input.id, WINDOWS)?;
        surface(host, cx, WINDOW_OPEN.id, act)
    }
}

impl<H: WindowHost + ?Sized> Call<H> for IndicatorSettingsInput {
    type Input = Self;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = CallSpec::untraced(INDICATOR_SETTINGS);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        let act = WindowAct::OpenIndicatorSettings(input.slot.get());
        surface(host, cx, INDICATOR_SETTINGS.id, act)
    }
}

impl<H: WindowHost + ?Sized> Call<H> for ToolboxDockInput {
    type Input = Self;
    type Answer = SurfaceResult;
    const SPEC: CallSpec = CallSpec::untraced(TOOLRAIL_DOCK_SET);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SurfaceResult, ControlError> {
        let act = WindowAct::SetToolboxDock(toolbox_dock(input.edge));
        surface(host, cx, TOOLRAIL_DOCK_SET.id, act)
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
