//! The `⋮` window menu as data: its groups, its rows and what each row is.
//!
//! The app paints this
//! table and carries out what a row asks; nothing here knows a pixel. Every row
//! names the behaviour it reaches, so a row without a named command cannot be
//! written and a menu cannot quietly become mouse-only. The rows that open a
//! window are [`crate::windows::WINDOWS`]'s, listed where an
//! [`Item::Windows`] stands.

use crate::windows::MenuSection;
use quantick_engine::invariant::Invariant as _;
use quantick_stores::save_effects::{OnPanes, SaveEffects};
use quantick_stores::ui_state::{AssetFolds, OrderFlowPanel, PanelSection};

/// One command row of the window menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RowId {
    SaveToWorkspace,
    WorkspaceSaveAsNew,
    WorkspaceNew,
    WorkspaceRename,
    WorkspaceAutosave,
    ManageWorkspaces,
    SaveDesk,
    TogglePanels,
    Alerts,
    CloseReplay,
    CommandPalette,
    Settings,
    DockL2,
    DockBubbles,
    DockSession,
    DockPaperTrading,
    DockTrades,
    DockStrategies,
    ToolbarLeft,
    ToolbarTop,
    ToolbarBottom,
    ToolbarHidden,
    ExportDesk,
    ImportDesk,
    RevealDesk,
    ResetStartupDesk,
    ReopenLastTabs,
}

/// A submenu of the window menu. They all open to the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SubmenuId {
    Workspace,
    Panels,
    Desk,
    Help,
    Layouts,
    Layout,
    MoveChart,
    OpenRecent,
}

/// Every submenu, for whoever has to walk the labels.
pub const SUBMENUS: &[SubmenuId] = &[
    SubmenuId::Workspace,
    SubmenuId::Panels,
    SubmenuId::Desk,
    SubmenuId::Help,
    SubmenuId::Layouts,
    SubmenuId::Layout,
    SubmenuId::MoveChart,
    SubmenuId::OpenRecent,
];

/// A stretch of a menu whose rows are computed from live state by the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveRows {
    DescribeStrategy,
    /// The layout book's tabs and the three edits the strip's own menu holds.
    LayoutBook,
    /// The canvas arrangements, from the layout registry.
    LayoutPresets,
    /// Show or hide the context charts, while the layout has any.
    ContextCharts,
    /// Fold the focused chart's indicator legend.
    Legend,
    /// `Chart N up` and `Chart N down`.
    ChartMoves,
    /// Workspace files opened before.
    RecentFiles,
    /// The saved workspaces, each with the tabs on it.
    WorkspaceList,
}

/// One line of a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Row(RowId),
    Submenu(SubmenuId),
    Live(LiveRows),
    /// The windows table's rows listed in this section.
    Windows(MenuSection),
    Caption(&'static str),
    Separator,
}

/// What a command row says and which named behaviour it reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub id: RowId,
    pub label: &'static str,
    /// The label while the row's switch is on, when it reads differently.
    pub label_when_on: Option<&'static str>,
    /// The behaviour's id in the operability table.
    pub behaviour: &'static str,
    pub hover: Option<&'static str>,
    pub disabled_hover: Option<&'static str>,
}

const fn row(id: RowId, label: &'static str, behaviour: &'static str) -> Row {
    Row {
        id,
        label,
        label_when_on: None,
        behaviour,
        hover: None,
        disabled_hover: None,
    }
}

const DOCK_BEHAVIOUR: &str = "dock.tab.open";
/// L2 and Bubbles are sections of the order-flow panel, no longer dock tabs.
const ORDERFLOW_PANEL_BEHAVIOUR: &str = "orderflow.settings.open";
const TOOLBAR_BEHAVIOUR: &str = "toolrail.dock.set";
const NO_EDITS_HOVER: &str = "This tab holds no edits";
/// Why Default's Rename and Delete are greyed, in the menu and the dialog.
pub const DEFAULT_PROTECTED_HOVER: &str = "Default is a locked built-in template; use Save as";

/// Every command row of the window menu, in no particular order.
pub const ROWS: &[Row] = &[
    Row {
        disabled_hover: Some(NO_EDITS_HOVER),
        ..row(
            RowId::SaveToWorkspace,
            "Save to workspace",
            "workspace.save_to",
        )
    },
    row(
        RowId::WorkspaceSaveAsNew,
        "Save as new\u{2026}",
        "workspace.save_as",
    ),
    Row {
        hover: Some("An empty workspace: no indicators. Asks its name first"),
        ..row(
            RowId::WorkspaceNew,
            "New workspace\u{2026}",
            "workspace.new",
        )
    },
    Row {
        disabled_hover: Some(DEFAULT_PROTECTED_HOVER),
        ..row(
            RowId::WorkspaceRename,
            "Rename workspace\u{2026}",
            "workspace.rename",
        )
    },
    row(
        RowId::WorkspaceAutosave,
        AUTOSAVE_MENU_ROW,
        "workspace.autosave.set",
    ),
    Row {
        hover: Some("Every workspace, with its Rename and Delete"),
        ..row(
            RowId::ManageWorkspaces,
            "Manage workspaces\u{2026}",
            "workspace.manage",
        )
    },
    Row {
        hover: Some(
            "Remember this arrangement — the tabs, the charts on each, the panels, the \
             timezone and the window — as what quantick opens on",
        ),
        ..row(RowId::SaveDesk, "Save desk", "desk.save")
    },
    Row {
        label_when_on: Some("Hide panels"),
        ..row(RowId::TogglePanels, "Show panels", "dock.toggle")
    },
    row(RowId::Alerts, "Alerts\u{2026}", "alerts.list"),
    row(RowId::CloseReplay, "Close Replay", "replay.close"),
    Row {
        disabled_hover: Some("Not built yet: it arrives with the market palette"),
        ..row(
            RowId::CommandPalette,
            "Command palette…",
            "window.command_palette.open",
        )
    },
    row(RowId::Settings, "Settings…", "settings.open"),
    row(RowId::DockL2, "L2", ORDERFLOW_PANEL_BEHAVIOUR),
    row(RowId::DockBubbles, "Bubbles", ORDERFLOW_PANEL_BEHAVIOUR),
    row(RowId::DockSession, "Session", DOCK_BEHAVIOUR),
    row(RowId::DockPaperTrading, "Paper trading", DOCK_BEHAVIOUR),
    row(RowId::DockTrades, "Trades", DOCK_BEHAVIOUR),
    row(RowId::DockStrategies, "Strategies", DOCK_BEHAVIOUR),
    row(RowId::ToolbarLeft, "Left", TOOLBAR_BEHAVIOUR),
    row(RowId::ToolbarTop, "Top", TOOLBAR_BEHAVIOUR),
    row(RowId::ToolbarBottom, "Bottom", TOOLBAR_BEHAVIOUR),
    row(RowId::ToolbarHidden, "Hidden", "toolrail.visible.toggle"),
    Row {
        hover: Some(
            "Save the whole cockpit — tabs, indicators, layers, drawing colours, footprint \
             and added symbols — as one file in your documents",
        ),
        ..row(RowId::ExportDesk, "Export desk to file…", "desk.export")
    },
    Row {
        hover: Some(
            "Open a workspace file. It replaces the cockpit on screen; a file that cannot \
             be read changes nothing.",
        ),
        ..row(RowId::ImportDesk, "Import desk from file…", "desk.import")
    },
    Row {
        hover: Some(
            "Open the folder quantick keeps your cockpit in, so you can see it and back it up",
        ),
        ..row(
            RowId::RevealDesk,
            "Show where it's saved",
            "workspace.reveal",
        )
    },
    Row {
        hover: Some(
            "Forget the saved workspace; the next launch opens on the configured default. \
             The charts on screen are left alone.",
        ),
        disabled_hover: Some(
            "Nothing saved yet — quantick already opens on the configured default",
        ),
        ..row(RowId::ResetStartupDesk, "Reset startup desk", "desk.forget")
    },
    Row {
        hover: Some(
            "Keep the arrangement automatically when the window closes. Off, only Save desk \
             changes what quantick opens on.",
        ),
        ..row(
            RowId::ReopenLastTabs,
            "Reopen last tabs on launch",
            "desk.reopen_on_launch.set",
        )
    },
];

/// The menu the `⋮` button opens.
pub const ROOT: &[Item] = &[
    Item::Row(RowId::SaveToWorkspace),
    Item::Row(RowId::SaveDesk),
    Item::Row(RowId::TogglePanels),
    Item::Row(RowId::Alerts),
    Item::Windows(MenuSection::Root),
    Item::Row(RowId::CloseReplay),
    Item::Separator,
    Item::Submenu(SubmenuId::Workspace),
    Item::Submenu(SubmenuId::Panels),
    Item::Submenu(SubmenuId::Desk),
    Item::Separator,
    Item::Row(RowId::CommandPalette),
    Item::Row(RowId::Settings),
    Item::Submenu(SubmenuId::Help),
];

/// A submenu's label and lines.
#[must_use]
pub const fn submenu(id: SubmenuId) -> (&'static str, &'static [Item]) {
    match id {
        SubmenuId::Workspace => (
            "Workspace",
            &[
                Item::Live(LiveRows::WorkspaceList),
                Item::Row(RowId::WorkspaceSaveAsNew),
                Item::Row(RowId::WorkspaceRename),
                Item::Row(RowId::WorkspaceAutosave),
                Item::Row(RowId::WorkspaceNew),
                Item::Row(RowId::ManageWorkspaces),
                Item::Separator,
                Item::Submenu(SubmenuId::Layouts),
                Item::Submenu(SubmenuId::Layout),
                Item::Live(LiveRows::ContextCharts),
                Item::Submenu(SubmenuId::MoveChart),
                Item::Live(LiveRows::Legend),
                Item::Separator,
                Item::Windows(MenuSection::Workspace),
            ],
        ),
        SubmenuId::Panels => (
            "Panels",
            &[
                Item::Live(LiveRows::DescribeStrategy),
                Item::Row(RowId::DockL2),
                Item::Row(RowId::DockBubbles),
                Item::Row(RowId::DockSession),
                Item::Row(RowId::DockPaperTrading),
                Item::Row(RowId::DockTrades),
                Item::Row(RowId::DockStrategies),
                Item::Windows(MenuSection::Panels),
                Item::Separator,
                Item::Caption("Drawing toolbar"),
                Item::Row(RowId::ToolbarLeft),
                Item::Row(RowId::ToolbarTop),
                Item::Row(RowId::ToolbarBottom),
                Item::Row(RowId::ToolbarHidden),
            ],
        ),
        SubmenuId::Desk => (
            "Desk",
            &[
                Item::Row(RowId::ExportDesk),
                Item::Row(RowId::ImportDesk),
                Item::Submenu(SubmenuId::OpenRecent),
                Item::Row(RowId::RevealDesk),
                Item::Separator,
                Item::Row(RowId::ResetStartupDesk),
                Item::Row(RowId::ReopenLastTabs),
            ],
        ),
        SubmenuId::Help => ("Help", &[Item::Windows(MenuSection::Help)]),
        SubmenuId::Layouts => ("Layouts", &[Item::Live(LiveRows::LayoutBook)]),
        SubmenuId::Layout => ("Layout", &[Item::Live(LiveRows::LayoutPresets)]),
        SubmenuId::MoveChart => ("Move chart", &[Item::Live(LiveRows::ChartMoves)]),
        SubmenuId::OpenRecent => ("Open recent", &[Item::Live(LiveRows::RecentFiles)]),
    }
}

/// The row with this id.
///
/// # Panics
/// Only if [`ROWS`] misses an id, which a test here rules out.
#[must_use]
pub fn row_of(id: RowId) -> &'static Row {
    ROWS.iter()
        .find(|row| row.id == id)
        .invariant("every row id has a row")
}

/// The legend row's label: while two charts are open it says which one, because
/// the trader cannot otherwise know which corner is about to change.
#[must_use]
pub fn legend_label(collapsed: bool, split: Option<&str>) -> String {
    let verb = if collapsed { "Show" } else { "Collapse" };
    match split {
        Some(pane) => format!("{verb} indicator legend ({pane})"),
        None => format!("{verb} indicator legend"),
    }
}

/// The name dialog's title when it makes a new workspace.
pub const SAVE_AS_DIALOG_TITLE: &str = "Save as new workspace";
/// The name dialog's title when it makes an empty one.
pub const NEW_DIALOG_TITLE: &str = "New workspace";
/// The name dialog's title when it renames one.
pub const RENAME_DIALOG_TITLE: &str = "Rename workspace";
pub const DIALOG_SAVE: &str = "Save";
pub const DIALOG_CANCEL: &str = "Cancel";
/// The autosave check as the menus name it.
pub const AUTOSAVE_MENU_ROW: &str = "Auto save layout changes";
/// The close prompt's buttons, Cancel first, the save last and default.
pub const CLOSE_CANCEL: &str = "Cancel";
pub const CLOSE_WITHOUT_SAVING: &str = "Close without saving";
/// The exit prompt's title and save when the script panel holds edits.
pub const EXIT_TITLE: &str = "Close quantick";
pub const EXIT_SAVE_SCRIPT: &str = "Save and close";
/// The exit prompt's button when other windows close with the main one.
pub const EXIT_CLOSE_ALL: &str = "Close all";

/// What that prompt says: the windows, by their titles.
#[must_use]
pub fn exit_windows_body(windows: &[String]) -> String {
    let all = windows.join(", ");
    format!("Closing the main window closes quantick, with every window: {all}.")
}
/// The switch prompt's middle button; Cancel and the save stand as the close's.
pub const SWITCH_WITHOUT_SAVING: &str = "Switch without saving";
/// The toast when a switch question was answered after its tab, its
/// workspace or its target changed: nothing is carried out.
pub const SWITCH_QUESTION_STALE: &str = "That switch no longer applies; nothing changed";

/// The close prompt's title: `Close WINZ26`.
#[must_use]
pub fn close_prompt_title(symbol: &str) -> String {
    format!("Close {symbol}")
}

/// The switch prompt's title: `Switch WINZ26 to Swing`.
#[must_use]
pub fn switch_prompt_title(symbol: &str, target: &str) -> String {
    format!("Switch {symbol} to {target}")
}

/// Why the market palette will not put a tab holding edits on another
/// workspace: it has no question to ask, so it names the way that does.
#[must_use]
pub fn switch_keeps_edits(workspace: &str, target: &str) -> String {
    format!(
        "This tab holds unsaved edits on {workspace}: save them, or switch it to {target} from the workspace menu, first"
    )
}

/// The close prompt's body: what a save does to the workspace and who follows
/// it, or `changes` by name where `saving` says nothing.
#[must_use]
pub fn close_prompt_body(
    workspace: &str,
    changes: &[String],
    saving: &SaveEffects,
    followers: &[String],
) -> String {
    let does = save_sentence(saving);
    let what = if changes.is_empty() || !does.is_empty() {
        String::new()
    } else {
        format!(" ({})", named(changes))
    };
    let mut body =
        format!("This tab changed its layout since {workspace} was last saved{what}.{does}");
    if !followers.is_empty() {
        body.push_str(&format!(" Saving also changes {}.", named(followers)));
    }
    body
}

/// ` Saving removes CVD from 5 panes; changes timeframe.`, removals first;
/// empty when `saving` is.
fn save_sentence(saving: &SaveEffects) -> String {
    let panes = |count: usize| match count {
        1 => "1 pane".to_owned(),
        count => format!("{count} panes"),
    };
    let on_panes = |word: &str, list: &[OnPanes]| -> Vec<String> {
        let mut groups: Vec<(usize, Vec<&str>)> = Vec::new();
        for (name, on) in list {
            match groups.iter_mut().find(|(count, _)| *count == on.len()) {
                Some((_, names)) => names.push(name),
                None => groups.push((on.len(), vec![name])),
            }
        }
        (groups.iter())
            .map(|(count, names)| format!("{} {word} {}", names.join(" and "), panes(*count)))
            .collect()
    };
    let mut changed = on_panes("on", &saving.changed);
    changed.extend(saving.other.iter().cloned());
    let whole = |count: usize| (count > 0).then(|| panes(count)).into_iter().collect();
    let does: Vec<String> = [
        ("closes", whole(saving.closed_panes)),
        ("removes", on_panes("from", &saving.removed)),
        ("opens", whole(saving.opened_panes)),
        ("adds", on_panes("to", &saving.added)),
        ("changes", changed),
    ]
    .into_iter()
    .filter(|(_, what)| !what.is_empty())
    .map(|(verb, what)| format!("{verb} {}", what.join(", ")))
    .collect();
    if does.is_empty() {
        String::new()
    } else {
        format!(" Saving {}.", does.join("; "))
    }
}

/// What a question about the unsaved edits of script `name` opens with.
#[must_use]
pub fn script_unsaved(name: &str) -> String {
    format!("{name} has edits that are not saved.")
}

/// The exit prompt's body when script `name` holds edits, with what saving
/// them does.
#[must_use]
pub fn exit_script_body(name: &str, at_stake: &[String]) -> String {
    let last = "If saving them fails, quantick stays open and says why.";
    let mut lines = vec![script_unsaved(name)];
    lines.extend(at_stake.iter().cloned());
    lines.push(last.to_owned());
    lines.join("\n")
}

/// Why a question about a script's edits is still up: its save was refused.
#[must_use]
pub fn script_save_refused(reason: &str) -> String {
    format!("Not saved: {reason}")
}

/// The toast after autosave wrote a tab through: only when other tabs follow.
#[must_use]
pub fn autosaved_toast(workspace: &str, followers: &[String]) -> Option<String> {
    (!followers.is_empty())
        .then(|| format!("{workspace} saved \u{b7} {} follows", named(followers)))
}

fn named(symbols: &[String]) -> String {
    symbols.join(", ")
}

/// The root row: `Save WINV26 to Scalp`.
#[must_use]
pub fn save_to_label(symbol: &str, workspace: &str) -> String {
    format!("Save {symbol} to {workspace}")
}

/// The toolbar's shorter form, where the symbol stands beside it.
#[must_use]
pub fn save_to_short_label(workspace: &str) -> String {
    format!("Save to {workspace}")
}

/// Save to names the tabs it will change before the click.
#[must_use]
pub fn save_to_hover(followers: &[String]) -> String {
    if followers.is_empty() {
        "No other tab changes".to_owned()
    } else {
        format!("Also changes {}", named(followers))
    }
}

/// The Manage workspaces dialog's title.
pub const MANAGE_DIALOG_TITLE: &str = "Manage workspaces";
pub const MANAGE_DELETE: &str = "Delete";
pub const MANAGE_CLOSE: &str = "Close";
/// The pill on the tab's own workspace, and the two column captions.
pub const MANAGE_CURRENT_PILL: &str = "CURRENT";
pub const MANAGE_WORKSPACE_CAPTION: &str = "WORKSPACE";
pub const MANAGE_TABS_CAPTION: &str = "TABS";
/// The line under Default's row.
pub const MANAGE_DEFAULT_NOTE: &str =
    "Locked built-in template, always available. Use Save as to keep your changes.";
/// The pencil's and the trash's hovers.
pub const MANAGE_RENAME_HOVER: &str = "Rename \u{b7} F2";
pub const MANAGE_DELETE_HOVER: &str = "Delete \u{b7} Del";
/// Why a row's pencil and trash rest while its name is typed.
pub const MANAGE_RENAMING_HOVER: &str = "Finish renaming first \u{b7} Enter or Esc";
/// A colour chip's hover.
pub const MANAGE_CHIP_HOVER: &str = "Change colour \u{b7} C";
/// The footer's keys, and the hint beside a name being typed.
pub const MANAGE_KEYS_HINT: &str = "F2 rename \u{b7} Del delete \u{b7} C colour";
pub const MANAGE_RENAME_HINT: &str = "Enter save \u{b7} Esc cancel";
/// The armed row's second button, and the Undo row's.
pub const MANAGE_KEEP: &str = "Keep";
pub const MANAGE_UNDO: &str = "Undo";
pub const MANAGE_UNDO_KEYS: &str = "Ctrl+Z";
/// The footer's way to a new workspace.
pub const MANAGE_NEW: &str = "New workspace\u{2026}";
/// The create dialogs' hint beside Save.
pub const DIALOG_ENTER_SAVES: &str = "Enter saves";

/// `A`, `A and B`, `A, B and C`.
fn listed(symbols: &[String]) -> String {
    match symbols {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The caption over the create dialogs' palette: `Colour · Petrol`.
#[must_use]
pub fn colour_caption(colour: &str) -> String {
    format!("Colour \u{b7} {colour}")
}

/// The hover on a row's tab count: the tabs it holds, by name.
#[must_use]
pub fn tab_names_hover(symbols: &[String]) -> String {
    if symbols.is_empty() {
        "No tab uses it".to_owned()
    } else {
        symbols.join(", ")
    }
}

/// `A keeps its edits`, `A and B keep their edits`.
fn keep_edits(kept: &[String]) -> String {
    let verb = if kept.len() == 1 {
        "keeps its"
    } else {
        "keep their"
    };
    format!("{} {verb} edits", listed(kept))
}

/// The row a delete leaves for ten seconds, naming the tabs as the
/// confirmation and the toast do: `Scalp deleted · WIN$N back on Default ·
/// WDO$N keeps its edits`.
#[must_use]
pub fn deleted_row_label(workspace: &str, adopted: &[String], kept: &[String]) -> String {
    let mut row = format!("{workspace} deleted");
    if !adopted.is_empty() {
        row.push_str(&format!(" \u{b7} {} back on Default", listed(adopted)));
    }
    if !kept.is_empty() {
        row.push_str(&format!(" \u{b7} {}", keep_edits(kept)));
    }
    row
}

/// What an Undo says: `Scalp is back`, or `Scalp is back as Orchid` when
/// its own colour was taken meanwhile.
#[must_use]
pub fn undone_label(workspace: &str, recoloured: Option<&str>) -> String {
    match recoloured {
        Some(colour) => format!("{workspace} is back as {colour}"),
        None => format!("{workspace} is back"),
    }
}

/// How many tabs use a workspace, as the dialog's row says it.
#[must_use]
pub fn tab_count_label(tabs: usize) -> String {
    match tabs {
        0 => "No tabs".to_owned(),
        1 => "1 tab".to_owned(),
        many => format!("{many} tabs"),
    }
}

/// The armed delete, stating what the confirmation does to each tab:
/// `Delete Scalp? ETHUSDT goes back to Default; SOLUSDT keeps its edits
/// there.`, the verbs following the counts.
#[must_use]
pub fn delete_armed_label(workspace: &str, adopted: &[String], kept: &[String]) -> String {
    let back = match adopted {
        [] => None,
        [_] => Some(format!("{} goes back to Default", listed(adopted))),
        _ => Some(format!("{} go back to Default", listed(adopted))),
    };
    match (back, kept.is_empty()) {
        (None, true) => format!("Delete {workspace}? No tab uses it."),
        (Some(back), true) => format!("Delete {workspace}? {back}."),
        (Some(back), false) => format!("Delete {workspace}? {back}; {} there.", keep_edits(kept)),
        (None, false) => format!("Delete {workspace}? {} on Default.", keep_edits(kept)),
    }
}

/// The toast after a switch, which says when edits were dropped.
#[must_use]
pub fn switched_toast(symbol: &str, workspace: &str, dropped_edits: bool) -> String {
    if dropped_edits {
        format!("{symbol} now uses {workspace}; its unsaved edits were dropped")
    } else {
        format!("{symbol} now uses {workspace}")
    }
}

/// The toast after Save to, naming the tabs that changed.
#[must_use]
pub fn saved_toast(workspace: &str, followers: &[String]) -> String {
    if followers.is_empty() {
        format!("Saved to {workspace}")
    } else {
        format!("Saved to {workspace}; {} changed", named(followers))
    }
}

#[must_use]
pub fn saved_as_toast(symbol: &str, workspace: &str) -> String {
    format!("{symbol} now uses the new workspace {workspace}")
}

#[must_use]
pub fn created_toast(symbol: &str, workspace: &str) -> String {
    format!("{symbol} now uses the new, empty workspace {workspace}")
}

#[must_use]
pub fn renamed_toast(from: &str, to: &str) -> String {
    format!("{from} is now {}", to.trim())
}

/// The toast after a delete, naming each tab and what became of it.
#[must_use]
pub fn deleted_toast(workspace: &str, adopted: &[String], kept_edits: &[String]) -> String {
    let mut toast = format!("Deleted {workspace}");
    if !adopted.is_empty() {
        toast.push_str(&format!("; {} moved to Default", named(adopted)));
    }
    if !kept_edits.is_empty() {
        let verb = if kept_edits.len() == 1 {
            "keeps its"
        } else {
            "keep their"
        };
        toast.push_str(&format!(
            "; {} {verb} edits as Default \u{2022}",
            named(kept_edits)
        ));
    }
    toast
}

/// What `About workspaces…` says. Written for what ships: an About page that
/// describes a control the trader cannot find is a false statement.
pub const ABOUT_WORKSPACES: &[&str] = &[
    "A workspace is a saved way of reading a market: which charts the tab shows (Flow, Time \
     or both), the context panes, the indicators on each pane, the layer toggles and the \
     footprint style. Keep one per kind of strategy and switch the tab between \
     them: Scalp for the open, Tape for a quiet range, Swing for the daily picture.",
    "Every tab is one market and uses one workspace; a new tab opens on Default. Any number of \
     tabs can share a workspace. With auto save on, an edit is written into the workspace a \
     second later and the other tabs on it follow. With it off, the tab holds its edits, \
     marked (•), until you choose Save, and closing the tab asks first.",
    "Drawings, anchored studies, pane timeframes, bar size and the paper position belong to \
     the market, never to the workspace: switching WINV26 from Scalp to Tape keeps its levels.",
    "Deleting a workspace moves the tabs on it to Default. A tab with unsaved edits keeps them, \
     marked Default •, so nothing is lost. Default cannot be deleted.",
];

/// A Settings switch's tooltip.
pub const PROGRESSIVE_HISTORY_HOVER: &str = "Feeds that fold minutes build candle history from now back, \
             a week at a time, so the chart fills in as it arrives; off asks \
             for the whole span at once. Feeds serving every interval ask \
             one page at the chart's own interval either way.";

/// A Settings switch's tooltip.
pub const VENUE_LEAD_IN_HOVER: &str = "A tick, volume, dollar or imbalance chart cannot fold venue \
             candles into its own bars, so it opens holding only the prints \
             this session saw. Switch this on to put the venue's 1-minute \
             candles in front of them anyway — counted apart from built bars \
             on the status bar — so yesterday is on screen to compare \
             against. They stay candles: a minute never becomes a tick bar, \
             and an indicator running across the seam is averaging both \
             kinds.";

/// Why a chart row is greyed while Home covers the canvas.
pub const HOME_SHOWN_HOVER: &str = "Home is on screen: pick a market first";

/// The section of the order-flow panel a row opens: L2 and Bubbles, which were
/// dock tabs.
#[must_use]
pub const fn panel_section_of(id: RowId) -> Option<PanelSection> {
    match id {
        RowId::DockL2 => Some(PanelSection::L2),
        RowId::DockBubbles => Some(PanelSection::Bubbles),
        _ => None,
    }
}

/// Why a row that opens a section of the order-flow panel cannot now, if it
/// cannot: the panel rides on the flow pane, so with none on screen, or Home
/// over the chart, opening it would do nothing a trader can see.
#[must_use]
pub const fn panel_row_blocked(chart_shown: bool, flow_pane_shown: bool) -> Option<&'static str> {
    if !chart_shown {
        Some(HOME_SHOWN_HOVER)
    } else if !flow_pane_shown {
        Some("No flow pane on screen")
    } else {
        None
    }
}

/// Whether a panel row reads selected: the panel is open and its section shows.
#[must_use]
pub fn panel_row_selected(
    panel: &OrderFlowPanel,
    folds: &AssetFolds,
    asset: &str,
    section: PanelSection,
) -> bool {
    panel.is_open() && folds.section_open(asset, section)
}

/// The legend row's tooltip.
pub const LEGEND_HOVER: &str = "Folds the healthy rows to a count on the focused chart. Errored \
     and stale indicators stay on it.";

/// The window's menu button, in the scene's list of title-strip controls.
pub const KEBAB_CONTROL: &str = "kebab";
/// The local-agent access pill, in the same list.
pub const AGENT_PILL_CONTROL: &str = "agent";
/// What the pill reads: an exposure, not a health state, so it wears amber and
/// no status dot.
pub const AGENT_PILL_LABEL: &str = "Agent on";

#[cfg(test)]
#[path = "window_menu_tests.rs"]
mod window_menu_tests;
