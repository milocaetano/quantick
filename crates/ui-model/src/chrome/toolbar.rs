//! Toolbar state and availability, independent of painting and host effects.
use std::collections::BTreeMap;

use quantick_control::wire::WireU64;
use quantick_control_handlers::replay::wire::{RECORD_SET_CAPABILITY_ID, RecordOp, RecordSetInput};
use quantick_control_handlers::trade_position::CLOSE_COMMAND;
use quantick_control_handlers::{trade, window_surface};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::window_surface::WINDOW_OPEN;
use quantick_control_wire::windows::REPLAY_BROWSER;
use quantick_control_wire::{history, market_palette, workspace};
use quantick_engine::Side;
use quantick_paper::plugin_api::top_bar::Act;
use quantick_session::paper::ClosePositionInput;
use quantick_session::window_act::WindowAct;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_sources::candles::OlderCandles;
use quantick_sources::config::FeedCapabilities;
use quantick_sources::history_reach::HistoryReach;
use quantick_sources::history_run::RunStatus;
use quantick_workspace::canvas::{LayoutMarks, PaneTree};

use crate::lamps::RowLamp;

/// A side effect the toolbar asks the app to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarAction {
    /// Switch the canvas to a named arrangement from the layout registry.
    ///
    /// Carries the registry entry rather than a copy of its shape, so the
    /// toolbar never holds a second opinion about what a layout contains.
    SetLayout(&'static quantick_workspace::canvas::LayoutPreset),
    /// Load back to a target: the main click's, or one the menu named.
    LoadHistory(HistoryReach),
    /// Stop the history run in flight and keep what arrived.
    CancelHistory,
    /// Open the palette in switch mode on this tab (the market button).
    SwitchMarket,
    /// Fetch and prepend one more span of older venue candles.
    ///
    /// The trade twin above and this one are two different records — a page of
    /// prints and a span of buckets — served by two different venue endpoints
    /// under two different capabilities. A feed can page one and not the
    /// other, so they are two actions rather than one with a mode.
    LoadOlderCandles,
    /// Show or hide the dock.
    ToggleDock,
    /// Open or close the window menu, hung from the toolbar's `≡`.
    ToggleWindowMenu,
    /// Open or close the layout popover, hung from the capsule's miniature.
    ToggleLayoutPopover,
    /// Open or close the ADD TO CANVAS menu, hung from the +.
    ToggleAddMenu,
    /// Open or close the workspace menu, hung from the capsule's name.
    ToggleWorkspaceMenu,
    /// Save the tab's edits to its workspace (the floppy, Ctrl+S).
    SaveWorkspace,
    /// Put the tab back on its workspace as saved (the capsule's revert).
    RevertWorkspace,
    /// Bring back what the revert dropped (the same slot, after a revert).
    UndoRevertWorkspace,
    /// Add a native indicator, by its catalog id
    /// (`quantick_indicators::native`). One variant for every native there
    /// will ever be — the menu is drawn from the catalog, so the toolbar
    /// never learns which natives exist.
    AddNative(&'static str),
    /// Flip an indicator's render-side eye toggle (no recompute).
    ToggleIndicatorHidden(u64),
    /// Remove an indicator.
    RemoveIndicator(u64),
    /// Load a script from the library, by index into `ToolbarModel::scripts`.
    AddScriptIndicator(usize),
    /// Open the settings dialog of an indicator.
    OpenIndicatorSettings(u64),
    /// Simulated market buy at the Trading tab's quantity (paper trading).
    PaperBuy,
    /// Simulated market sell at the Trading tab's quantity (paper trading).
    PaperSell,
    /// Exit the open simulated position at the next print.
    PaperClose,
    /// Turn the open simulated position around at the next print.
    PaperReverse,
    /// The read-only `orders →` notice: open the Trading panel on its
    /// account list.
    OpenAccountList,
    /// A button of a lamp's card: the named call it sends.
    LampAct(Act),
    /// Start or stop recording the market of this tab, from the record popover.
    Record { tab: u64, start: bool },
    /// Open the Replay page, from the record popover.
    OpenReplay,
}

pub use ToolbarAction as Action;

impl ToolbarAction {
    /// The workspace command a capsule button stands for: the window runs it
    /// through the same step the menu and the control call take.
    #[must_use]
    pub fn workspace_command(self) -> Option<WorkspaceCommand> {
        match self {
            Self::SaveWorkspace => Some(WorkspaceCommand::SaveTo),
            Self::RevertWorkspace => Some(WorkspaceCommand::Revert),
            Self::UndoRevertWorkspace => Some(WorkspaceCommand::UndoRevert),
            _ => None,
        }
    }

    /// The named call a button stands for, run as the trader's hand.
    #[must_use]
    pub fn invoke(self) -> Option<Invoke> {
        let window = |act| Some(window_surface::by_hand(act));
        match self {
            Self::SetLayout(preset) => Some(workspace::apply_preset(preset.id)),
            Self::LoadHistory(reach) => Some(history::load(reach.token())),
            Self::CancelHistory => Some(history::cancel()),
            Self::LoadOlderCandles => Some(history::load_older_candles()),
            Self::SwitchMarket => Some(market_palette::show_palette(true)),
            Self::PaperBuy => Some(trade::market_by_ticket(Side::Buy)),
            Self::PaperSell => Some(trade::market_by_ticket(Side::Sell)),
            Self::PaperClose => Some(Invoke::new(CLOSE_COMMAND, &ClosePositionInput::default())),
            Self::PaperReverse => Some(trade::reverse()),
            Self::LampAct(act) => {
                let input: BTreeMap<_, _> = act.input.iter().copied().collect();
                Some(Invoke::new(CommandId::new(act.call), &input))
            }
            Self::ToggleDock => window(WindowAct::ToggleDock),
            Self::OpenReplay => window(WindowAct::Open(REPLAY_BROWSER)),
            Self::Record { tab, start } => {
                let op = if start {
                    RecordOp::Start
                } else {
                    RecordOp::Stop
                };
                let tab_id = Some(WireU64::new(tab));
                let call = CommandId::new(RECORD_SET_CAPABILITY_ID);
                Some(Invoke::new(call, &RecordSetInput { tab_id, op }))
            }
            Self::OpenIndicatorSettings(slot) => window(WindowAct::OpenIndicatorSettings(slot)),
            // Popovers and menus: the window's own state, toggled as the toolbar draws.
            Self::ToggleWindowMenu
            | Self::ToggleLayoutPopover
            | Self::ToggleAddMenu
            | Self::ToggleWorkspaceMenu => None,
            // Run by the capsule, through `workspace_command`.
            Self::SaveWorkspace | Self::RevertWorkspace | Self::UndoRevertWorkspace => None,
            // Need the active tab or the desk: the window's `apply_toolbar_action`.
            Self::OpenAccountList
            | Self::AddNative(_)
            | Self::ToggleIndicatorHidden(_)
            | Self::RemoveIndicator(_)
            | Self::AddScriptIndicator(_) => None,
        }
    }

    /// Whether the window toasts why the call of [`Self::invoke`] was refused.
    /// The desk toasts a refused trade itself; a window call stays silent.
    #[must_use]
    pub fn toasts_refusal(self) -> bool {
        match self {
            Self::LampAct(act) => act.call != WINDOW_OPEN.id,
            Self::Record { .. } => true,
            action => action == Self::LoadOlderCandles,
        }
    }
}

/// The capsule's revert slot, left of the +: empty, a revert while the tab
/// holds unsaved layout edits, or its undo once a revert dropped them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RevertSlot {
    #[default]
    Empty,
    /// Carries its hover: what a revert puts back.
    Revert(String),
    Undo,
}

/// The undo's hover, and its label in the observer scene.
pub const UNDO_REVERT_HOVER: &str = "Restore discarded changes";

/// What pressing the revert slot does: the action, its hover (the scene's
/// label too) and the call it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevertPress<'a> {
    pub action: ToolbarAction,
    pub hover: &'a str,
    pub capability: &'static str,
}

impl RevertSlot {
    /// The slot for `tab` on `book`, named `workspace` on the capsule.
    #[must_use]
    pub fn for_tab(
        book: &quantick_workspace::workspace_book::WorkspaceBook,
        tab: u64,
        workspace: &str,
    ) -> Self {
        // With autosave on an edit is on its way: nothing to discard.
        let held = book.tab_state(tab).is_some_and(|state| state.modified);
        let changes = if held {
            book.layout_changes(tab)
        } else {
            Vec::new()
        };
        Self::of(workspace, &changes, book.can_undo_revert(tab))
    }

    /// The slot for a tab: `changes` in [`quantick_workspace::workspace_recipe::WorkspaceRecipe::changes_from`]'s
    /// words. Edits of its own come first: a revert drops them before any undo.
    #[must_use]
    pub fn of(workspace: &str, changes: &[String], can_undo: bool) -> Self {
        if !changes.is_empty() {
            let listed = changes.join(", ");
            return Self::Revert(format!(
                "Discard layout changes, back to \u{201c}{workspace}\u{201d} as saved: {listed}"
            ));
        }
        if can_undo { Self::Undo } else { Self::Empty }
    }

    /// What the slot does when pressed: none while empty.
    #[must_use]
    pub fn press(&self) -> Option<RevertPress<'_>> {
        use quantick_control_wire::workspace_calls as calls;
        let (action, hover, capability) = match self {
            Self::Empty => return None,
            Self::Revert(hover) => (
                ToolbarAction::RevertWorkspace,
                hover.as_str(),
                calls::WORKSPACE_REVERT_CAPABILITY_ID,
            ),
            Self::Undo => (
                ToolbarAction::UndoRevertWorkspace,
                UNDO_REVERT_HOVER,
                calls::WORKSPACE_REVERT_UNDO_CAPABILITY_ID,
            ),
        };
        Some(RevertPress {
            action,
            hover,
            capability,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Capsule {
    pub tree: PaneTree,
    pub workspace: String,
    /// The workspace's colour: the capsule's tint, border and left bar.
    pub colour: Option<quantick_stores::workspaces::WorkspaceColour>,
    pub unsaved: bool,
    pub marks: LayoutMarks,
    pub revert: RevertSlot,
    pub menu_open: bool,
    pub door_open: bool,
    pub door_hover: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplaySource {
    pub label: String,
    pub hover: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryButton {
    pub main: HistoryReach,
    pub status: RunStatus,
    pub tz: quantick_engine::civil::TzOffset,
}
impl HistoryButton {
    pub fn action(self) -> Action {
        if self.status.running() {
            Action::CancelHistory
        } else {
            Action::LoadHistory(self.main)
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub capsule: Capsule,
    pub market: (char, String),
    pub replay: Option<ReplaySource>,
    pub focused_bars: quantick_engine::bar_registry::BarConfiguration,
    pub history: HistoryButton,
    pub history_candles: usize,
    pub older_candles: OlderCandles,
    pub capabilities: FeedCapabilities,
    pub dock_visible: bool,
    pub paper: quantick_paper::desk::TradeBar,
    /// The lamps, in the row's order.
    pub lamps: Vec<RowLamp>,
    /// The record icon; none while the tab replays.
    pub record: Option<record::Record>,
}
#[derive(Default)]
pub struct State {
    pub snapshot: Option<Snapshot>,
}
pub enum Intent {
    Refresh(Box<Snapshot>),
    Actions(Vec<Action>),
}
#[derive(Debug, Default, PartialEq)]
pub struct Effects(pub Vec<Action>);
pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;
    fn update(state: &mut State, intent: Intent) -> Effects {
        match intent {
            Intent::Refresh(snapshot) => {
                if state.snapshot.as_ref() != Some(&*snapshot) {
                    state.snapshot = Some(*snapshot);
                }
                Effects::default()
            }
            Intent::Actions(actions) => {
                let Some(snapshot) = state.snapshot.as_mut() else {
                    return Effects::default();
                };
                Effects(
                    actions
                        .into_iter()
                        .filter(|action| snapshot.available(*action))
                        .collect(),
                )
            }
        }
    }
}
impl Snapshot {
    pub fn available(&self, action: Action) -> bool {
        match action {
            Action::LoadHistory(_) => {
                self.capabilities.history_paging && !self.history.status.running()
            }
            Action::CancelHistory => self.history.status.running(),
            Action::LoadOlderCandles => self.older_candles.is_available(),
            Action::PaperBuy => self.paper.entry_block(Side::Buy).is_none(),
            Action::PaperSell => self.paper.entry_block(Side::Sell).is_none(),
            Action::PaperReverse => self.paper.blocked.is_none() && self.paper.close.is_some(),
            Action::PaperClose => self.paper.close.is_some(),
            Action::OpenAccountList => self.paper.notice.is_some(),
            Action::Record { tab, .. } => self.record.as_ref().is_some_and(|r| r.tab == tab),
            Action::LampAct(act) => {
                let mut cards = self.lamps.iter().filter_map(RowLamp::card);
                cards.any(|card| card.acts.contains(&act))
            }
            _ => true,
        }
    }
    pub fn history_menu_reachable(&self) -> bool {
        self.capabilities.history_paging || self.capabilities.ohlcv_history
    }
}

impl Capsule {
    pub fn marks(&self) -> (&str, bool, bool) {
        (&self.workspace, self.unsaved, self.marks.layout_unsaved)
    }
}

/// One answer for the pane headers and source controls.
pub fn available_bar_inputs(
    capabilities: FeedCapabilities,
) -> quantick_engine::bar_selection::BarInputAvailability {
    quantick_engine::bar_selection::BarInputAvailability {
        traded_volume: capabilities.traded_volume,
    }
}
impl HistoryButton {
    pub fn label(self, clock: &str, cancel: &str) -> String {
        let at = |ms| quantick_engine::civil::fmt_weekday_minute(ms, self.tz);
        match self.status {
            RunStatus::Idle => format!("{clock} History: {}", self.main.label()),
            RunStatus::Queued(reach) => format!("Queued {}\u{2026} {cancel}", reach.label()),
            RunStatus::Loading(progress) | RunStatus::Paused(progress) => format!(
                "Loading {}\u{2026} back to {} {cancel}",
                progress.reach.label(),
                at(progress.oldest_ms)
            ),
        }
    }
}

#[path = "toolbar/capsule_scene.rs"]
pub mod capsule_scene;
#[path = "toolbar/record.rs"]
pub mod record;

#[cfg(test)]
#[path = "toolbar_tests.rs"]
mod toolbar_tests;
