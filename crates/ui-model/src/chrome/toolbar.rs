//! Toolbar state and availability, independent of painting and host effects.
use quantick_control_handlers::window_act::WindowAct;
use quantick_engine::Side;
use quantick_session::paper::TradeCommand;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_sources::candles::OlderCandles;
use quantick_sources::config::FeedCapabilities;
use quantick_sources::history_reach::HistoryReach;
use quantick_sources::history_run::RunStatus;
use quantick_workspace::canvas::{LayoutMarks, PaneTree};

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
    /// What the REC control beside the symbol asked for.
    DealRecording(quantick_replay::recorder::DealRecordingAction),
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
    /// The day card's "Discipline rules…": open the Discipline window.
    OpenDiscipline,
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

    /// The trade a paper button stands for, sent to the active tab's desk as
    /// every surface sends it.
    #[must_use]
    pub fn trade_command(self) -> Option<TradeCommand> {
        match self {
            Self::PaperBuy => Some(TradeCommand::Market { side: Side::Buy }),
            Self::PaperSell => Some(TradeCommand::Market { side: Side::Sell }),
            Self::PaperClose => Some(TradeCommand::Close),
            Self::PaperReverse => Some(TradeCommand::Reverse),
            _ => None,
        }
    }

    /// The window act a button stands for: the window runs it through the
    /// same owner the menu row and the pane ask reach.
    #[must_use]
    pub fn window_act(self) -> Option<WindowAct> {
        match self {
            Self::ToggleDock => Some(WindowAct::ToggleDock),
            Self::OpenIndicatorSettings(slot) => Some(WindowAct::OpenIndicatorSettings(slot)),
            Self::OpenDiscipline => Some(WindowAct::Open(
                quantick_control_handlers::wire::windows::DISCIPLINE,
            )),
            _ => None,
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
        use quantick_control_handlers::workspace_book as calls;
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
    pub deal_recording: Option<quantick_replay::recorder::RecordingView>,
    pub focused_bars: quantick_engine::bar_registry::BarConfiguration,
    pub history: HistoryButton,
    pub history_candles: usize,
    pub older_candles: OlderCandles,
    pub capabilities: FeedCapabilities,
    pub dock_visible: bool,
    pub paper: quantick_paper::desk::TradeBar,
    /// The trading lock's day signal and card; `None` hides them.
    pub discipline: Option<crate::discipline::DayView>,
}
#[derive(Default)]
pub struct State {
    pub snapshot: Option<Snapshot>,
}
pub enum Intent {
    Refresh(Box<Snapshot>),
    Actions(Vec<Action>),
}
#[derive(Debug, PartialEq)]
pub enum Effect {
    Action(Action),
}
#[derive(Debug, Default, PartialEq)]
pub struct Effects(pub Vec<Effect>);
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
                        .filter_map(|action| {
                            if !snapshot.available(action) {
                                return None;
                            }
                            Some(Effect::Action(action))
                        })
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
            Action::PaperBuy | Action::PaperSell => self.paper.blocked.is_none(),
            Action::PaperReverse => self.paper.blocked.is_none() && self.paper.close.is_some(),
            Action::PaperClose => self.paper.close.is_some(),
            Action::OpenAccountList => self.paper.notice.is_some(),
            Action::OpenDiscipline => self.discipline.is_some(),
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
    recording: Option<&quantick_replay::recorder::RecordingView>,
) -> quantick_engine::bar_selection::BarInputAvailability {
    quantick_engine::bar_selection::BarInputAvailability {
        traded_volume: capabilities.traded_volume,
        deal_counter: capabilities.deal_counter,
        deal_count: recording
            .is_some_and(quantick_replay::recorder::RecordingView::deal_count_available),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_revert_slot_lists_what_comes_back_and_offers_the_undo_only_when_clean() {
        let changes = ["timeframe".to_owned(), "EMA".to_owned()];
        let revert = RevertSlot::of("Scalp", &changes, true);
        let press = revert.press().unwrap();
        assert_eq!(press.action, ToolbarAction::RevertWorkspace);
        assert_eq!(press.capability, "workspace.revert");
        assert_eq!(
            press.hover,
            "Discard layout changes, back to \u{201c}Scalp\u{201d} as saved: timeframe, EMA"
        );
        let undo = RevertSlot::of("Scalp", &[], true);
        let press = undo.press().unwrap();
        assert_eq!(press.action, ToolbarAction::UndoRevertWorkspace);
        assert_eq!(
            (press.hover, press.capability),
            (UNDO_REVERT_HOVER, "workspace.revert.undo")
        );
        assert_eq!(RevertSlot::of("Scalp", &[], false), RevertSlot::Empty);
        assert_eq!(RevertSlot::Empty.press(), None);
    }

    #[test]
    fn each_capsule_button_names_its_workspace_command_and_no_other_action_does() {
        let named = [
            (ToolbarAction::SaveWorkspace, WorkspaceCommand::SaveTo),
            (ToolbarAction::RevertWorkspace, WorkspaceCommand::Revert),
            (
                ToolbarAction::UndoRevertWorkspace,
                WorkspaceCommand::UndoRevert,
            ),
        ];
        for (action, command) in named {
            assert_eq!(action.workspace_command(), Some(command));
        }
        assert_eq!(ToolbarAction::ToggleDock.workspace_command(), None);
    }

    #[test]
    fn each_trade_and_window_button_names_its_command_and_no_other_action_does() {
        use ToolbarAction as A;
        let market = |side| Some(TradeCommand::Market { side });
        let rows = [
            (A::PaperBuy, market(Side::Buy), None),
            (A::PaperSell, market(Side::Sell), None),
            (A::PaperClose, Some(TradeCommand::Close), None),
            (A::PaperReverse, Some(TradeCommand::Reverse), None),
            (A::ToggleDock, None, Some(WindowAct::ToggleDock)),
            (
                A::OpenIndicatorSettings(7),
                None,
                Some(WindowAct::OpenIndicatorSettings(7)),
            ),
            (A::OpenDiscipline, None, Some(WindowAct::Open("discipline"))),
            // Opens the Trading tab and presses the route list: its own arm.
            (A::OpenAccountList, None, None),
            (A::SaveWorkspace, None, None),
            (A::AddNative("native.ema"), None, None),
        ];
        for (action, trade, act) in rows {
            assert_eq!(action.trade_command(), trade, "{action:?} trade");
            assert_eq!(action.window_act(), act, "{action:?} window act");
        }
    }

    #[test]
    fn the_history_button_names_its_target_and_cancels_a_run() {
        use quantick_sources::history_reach::ReachProgress;
        let tz = quantick_engine::civil::TzOffset::new(-180);
        let idle = HistoryButton {
            main: HistoryReach::Sessions(1),
            status: RunStatus::Idle,
            tz,
        };
        assert!(idle.label("clock", "cancel").ends_with("Yesterday"));
        // Thursday 2026-10-01 13:14 UTC is 10:14 at UTC-03:00.
        let loading = HistoryButton {
            status: RunStatus::Loading(ReachProgress {
                reach: HistoryReach::Sessions(5),
                oldest_ms: 1_790_860_440_000,
                sessions_reached: 2,
                traded_ms: 0,
                prints_pulled: 0,
                pages: 3,
            }),
            ..idle
        };
        let label = loading.label("clock", "cancel");
        assert!(
            label.starts_with("Loading 5 days\u{2026} back to Thu 10:14"),
            "{label}"
        );
        let queued = HistoryButton {
            status: RunStatus::Queued(HistoryReach::Hours(2)),
            ..idle
        };
        assert!(queued.label("clock", "cancel").starts_with("Queued +2 h"));
        assert!(
            quantick_session::HistoryPagingOff::NothingToPage
                .hover()
                .contains("only streams forward"),
            "and a feed that cannot page gets the other reason, not the run's"
        );
    }

    #[test]
    fn the_history_button_loads_its_target_and_cancels_queued_or_running_work() {
        let button = HistoryButton {
            main: HistoryReach::Sessions(1),
            status: RunStatus::Idle,
            tz: quantick_engine::civil::TzOffset::new(-180),
        };
        assert_eq!(
            button.action(),
            Action::LoadHistory(HistoryReach::Sessions(1))
        );
        let queued = HistoryButton {
            status: RunStatus::Queued(HistoryReach::Hours(2)),
            ..button
        };
        assert_eq!(queued.action(), Action::CancelHistory);
        let running = HistoryButton {
            status: RunStatus::Loading(quantick_sources::history_reach::ReachProgress {
                reach: HistoryReach::Sessions(5),
                oldest_ms: 1_790_860_440_000,
                sessions_reached: 2,
                traded_ms: 0,
                prints_pulled: 0,
                pages: 3,
            }),
            ..button
        };
        assert_eq!(running.action(), Action::CancelHistory);
    }
}
