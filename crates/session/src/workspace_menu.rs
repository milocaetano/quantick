//! The workspace menus' state, apart from their pixels: the status bar cell's
//! menu, the Manage workspaces dialog whose delete asks twice, the dialog that
//! asks for a name, the close that asks per tab holding edits and the switch
//! that asks before it drops them.

use crate::close_queue::{CloseAnswer, CloseQueue, CloseScope};
use crate::colour_popover::{ColourIntent, ColourPopover};
pub use crate::manage_workspaces::{DeleteClick, ManageDialog, ManageIntent};
use crate::switch_prompt::{SwitchAnswer, SwitchPrompt};
use quantick_stores::workspaces::{WorkspaceBook, WorkspaceColour, parse_typed_hex};
use quantick_workspace::workspace_book::DEFAULT_WORKSPACE;

/// What a workspace row or the dialog asked the window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceCommand {
    /// Put the active tab on this workspace, asking first when the switch
    /// would drop edits.
    Set(String),
    /// The switch prompt's answer.
    AnswerSwitch(SwitchAnswer),
    /// Write the active tab's edits into its workspace.
    SaveTo,
    /// Drop the active tab's unsaved layout edits: `workspace.revert`.
    Revert,
    /// Bring back what the last revert dropped: `workspace.revert.undo`.
    UndoRevert,
    /// Turn "auto save layout changes" on or off.
    SetAutosave(bool),
    BeginSaveAs,
    /// Ask the name of a new, empty workspace. Nothing changes before Enter.
    BeginNew,
    /// Ask a new name for this workspace.
    BeginRename(String),
    /// Open the Manage workspaces dialog.
    BeginManage,
    /// The dialog's Enter.
    SubmitDialog,
    /// The name dialog's Cancel, its close button or Esc.
    CloseDialog,
    /// Close these tabs, or exit, asking first per tab holding edits.
    Close(CloseScope, Vec<u64>),
    /// The close prompt's answer.
    AnswerClose(CloseAnswer),
    /// The save the exit owed the script panel was made, or why it was refused.
    ScriptSaved(Option<String>),
    /// A press in the header swatch's palette popover.
    Colour(ColourIntent),
    /// A press or key in Manage workspaces.
    Manage(ManageIntent),
    /// A press in the create dialog's palette.
    NameColour(ColourIntent),
    CreationTimeframe(u64),
    CreationCharts(usize),
}

/// What the name dialog is asking for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameDialogMode {
    SaveAsNew,
    /// An empty recipe, made and applied only on Enter.
    New,
    Rename {
        from: String,
    },
}

/// The dialog that asks for a workspace name.
#[derive(Debug, Clone, PartialEq)]
pub struct NameDialog {
    /// The tab whose menu asked: the dialog shows in that tab's window and
    /// Enter acts on that tab, whichever window has the focus.
    pub tab: u64,
    pub mode: NameDialogMode,
    pub name: String,
    /// Why the last Enter was refused, shown under the field.
    pub refusal: Option<String>,
    /// The field takes the keyboard on the dialog's first frame, and again
    /// after a refusal, so the trader retypes without reaching for the mouse.
    pub wants_focus: bool,
    /// The create dialogs' colour, as a call names it (`petrol`,
    /// `#3A7BD5`): the next free one until a pick; `None` for a rename.
    pub colour: Option<String>,
    /// The create dialogs' palette: its focus and Custom.
    pub palette: ColourPopover,
    pub creation: quantick_workspace::workspace_book::WorkspaceCreation,
}

/// The menus' state across frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkspaceMenuState {
    /// The tab whose cell opened the menu, while it is open. The menu shows
    /// and acts in the window presenting that tab, so a torn-off window's
    /// cell never reaches another window's tab.
    pub chip_menu: Option<u64>,
    /// The words typed in the open menu's filter field.
    pub filter: String,
    /// The list row, among those the filter shows, that Up and Down moved
    /// to and Enter takes.
    pub focus: Option<usize>,
    /// The list's scroll offset as last drawn, in points.
    pub scroll: f32,
    /// The next frame scrolls the list to the focus, else the current row.
    reveal: bool,
    /// A capture staged the menu before the window presented its tab: the
    /// first frame that shows the cell carries it there (a replay opening
    /// at launch hands the window a new tab).
    staged: bool,
    pub manage: Option<ManageDialog>,
    pub dialog: Option<NameDialog>,
    pub close: CloseQueue,
    /// The switch waiting for an answer before it drops edits.
    pub switch: SwitchPrompt,
    /// The palette popover under the header swatch, while it is open.
    pub colour: Option<ColourPopover>,
    /// A capture staged a dialog before the window presented its tab.
    staged_dialog: bool,
}

impl WorkspaceMenuState {
    /// Whether a close or a switch question is up: the window's keys stand
    /// down for it, so Esc and Enter answer it alone.
    #[must_use]
    pub fn asking(&self) -> bool {
        self.close.question().is_some()
            || self.close.script_question().is_some()
            || self.close.windows_question().is_some()
            || self.switch.question().is_some()
    }

    /// The cell of `tab` was clicked, or its shortcut pressed: open the menu
    /// on that tab, or close it when it was already open there.
    pub fn toggle_chip_menu(&mut self, tab: u64) {
        self.chip_menu = (self.chip_menu != Some(tab)).then_some(tab);
        self.filter.clear();
        (self.focus, self.scroll, self.reveal) = (None, 0.0, true);
        self.colour = None;
    }

    /// The header swatch: open the palette popover over the menu, or close it.
    pub fn toggle_colour(&mut self) {
        self.colour = match self.colour {
            Some(_) => None,
            None => Some(ColourPopover::default()),
        };
    }

    /// The end of a frame on the open menu: `asked` the press, if any.
    /// While the popover is open, Esc or a click outside closes only it; a
    /// colour press never closes the menu; otherwise a press, Esc or a click
    /// outside closes the menu.
    pub fn settle(&mut self, asked: Option<&Option<WorkspaceCommand>>, escape: bool, out: bool) {
        let colour = matches!(asked, Some(Some(WorkspaceCommand::Colour(_))));
        if self.colour.is_some() && (escape || out) {
            self.colour = None;
        } else if !colour && (asked.is_some() || escape || out) {
            self.close_chip_menu();
        }
    }

    /// The filter's words changed: the focus goes back to the field, from
    /// which Enter takes the first match and Down steps onto it.
    pub fn filter_changed(&mut self) {
        (self.focus, self.scroll, self.reveal) = (None, 0.0, true);
    }

    /// Whether the filter narrows the list.
    fn filtering(&self) -> bool {
        !self.filter.trim().is_empty()
    }

    /// Up (`down` false) or Down among `rows` list rows, from the focus or
    /// else the tab's `current` row; it stops at either end.
    pub fn move_focus(&mut self, down: bool, rows: usize, current: Option<usize>) {
        let last = rows.checked_sub(1);
        let from = if self.filtering() {
            self.focus
        } else {
            self.focus.or(current)
        };
        self.focus = match (from, last) {
            (_, None) => None,
            (None, Some(last)) => Some(if down { 0 } else { last }),
            (Some(at), Some(last)) if down => Some((at + 1).min(last)),
            (Some(at), Some(last)) => Some(at.min(last).saturating_sub(1)),
        };
        self.reveal = true;
    }

    /// A frame's Down, Up and Enter among `rows` list rows: the focus moved
    /// from the tab's `current` row, and the row Enter takes, if pressed.
    pub fn keys(
        &mut self,
        pressed: [bool; 3],
        rows: usize,
        current: Option<usize>,
    ) -> Option<usize> {
        let [down, up, enter] = pressed;
        if down || up {
            self.move_focus(down, rows, current);
        }
        enter.then(|| self.enter(rows)).flatten()
    }

    /// The row Enter takes among `rows`: the focused one, else the first
    /// match while the filter narrows the list, while the list holds it.
    #[must_use]
    pub fn enter(&self, rows: usize) -> Option<usize> {
        let first = self.filtering().then_some(0);
        self.focus.or(first).filter(|&at| at < rows)
    }

    /// The list was drawn scrolled to `offset` points.
    pub fn scrolled(&mut self, offset: f32) {
        self.scroll = offset;
    }

    /// The offset the list draws at this frame, in whole points so its rows
    /// and the rule under it land on pixels: [`Self::reveal`]'s once the menu
    /// is `ready` to show, else where it was.
    pub fn offset(&mut self, current: Option<usize>, view_pt: f32, ready: bool) -> f32 {
        let revealed = ready.then(|| self.reveal(current, view_pt)).flatten();
        revealed.unwrap_or(self.scroll).round()
    }

    /// The offset the list scrolls to this frame, if an opening or a moved
    /// focus asks: the least move that shows the focus, else the `current`
    /// row, whole in a list `view_pt` tall.
    pub fn reveal(&mut self, current: Option<usize>, view_pt: f32) -> Option<f32> {
        if !std::mem::take(&mut self.reveal) {
            return None;
        }
        let top = self.focus.or(current).unwrap_or(0) as f32 * CHIP_MENU_ROW_PT;
        let view = (view_pt - CHIP_MENU_LIST_PAD_PT).max(CHIP_MENU_ROW_PT);
        let offset = if top < self.scroll {
            top
        } else {
            self.scroll.max(top + CHIP_MENU_ROW_PT - view)
        };
        self.scroll = offset;
        Some(offset)
    }

    pub fn close_chip_menu(&mut self) {
        self.chip_menu = None;
        self.colour = None;
    }

    /// Open the Manage workspaces dialog in the window presenting `tab`.
    pub fn open_manage(&mut self, tab: u64) {
        self.manage = Some(ManageDialog::new(tab));
    }

    pub fn close_manage(&mut self) {
        self.manage = None;
    }

    /// Open a surface on `tab` as a capture asks (`QUANTICK_WORKSPACE_MENU`):
    /// `cell` the cell's menu, `cell:colour` with its palette popover,
    /// `cell:colour:ask=<word>` with the swap question on that colour,
    /// `cell:colour:custom=<hex>` with Custom open on those words, `manage`
    /// the dialog, `manage:<face>` on one of [`ManageDialog::stage`]'s faces,
    /// `save_as` and `new` the create dialogs (their name and colour are the
    /// handler's to fill), `save_as:custom=<hex>` with Custom open on those
    /// words. Answers false, opening nothing, for any other token.
    pub fn stage(&mut self, tab: u64, token: &str) -> bool {
        let (surface, row) = token.split_once(':').unwrap_or((token, ""));
        if let ("cell", Some(popover)) = (surface, row.strip_prefix("colour")) {
            let mut colour = ColourPopover::default();
            match popover
                .strip_prefix(':')
                .and_then(|face| face.split_once('='))
            {
                None if popover.is_empty() => {}
                Some(("ask", word)) => colour.ask(word),
                Some(("custom", hex)) => (colour.custom, colour.hex) = (true, hex.to_owned()),
                _ => return false,
            }
            self.toggle_chip_menu(tab);
            (self.colour, self.staged) = (Some(colour), true);
            return true;
        }
        match (surface, row) {
            ("cell", "") => {
                self.toggle_chip_menu(tab);
                self.staged = true;
            }
            ("manage", "") => self.open_manage(tab),
            ("manage", face) => {
                let mut dialog = ManageDialog::new(tab);
                if !dialog.stage(face) {
                    return false;
                }
                self.manage = Some(dialog);
            }
            ("save_as" | "new", face) => {
                let custom = face.strip_prefix("custom=");
                if !face.is_empty() && custom.is_none() {
                    return false;
                }
                if surface == "new" {
                    self.open_new(tab);
                } else {
                    self.open_save_as(tab);
                }
                if let (Some(hex), Some(dialog)) = (custom, self.dialog.as_mut()) {
                    (dialog.palette.custom, dialog.palette.hex) = (true, hex.to_owned());
                }
            }
            _ => return false,
        }
        self.staged_dialog = surface != "cell";
        true
    }

    /// The first frame presenting a market tab carries a staged dialog
    /// there, as [`Self::follow_cell`] carries a staged menu.
    pub fn follow_staged(&mut self, tab: u64, shown: bool) {
        if shown && std::mem::take(&mut self.staged_dialog) {
            if let Some(dialog) = &mut self.manage {
                dialog.tab = tab;
            }
            if let Some(dialog) = &mut self.dialog {
                dialog.tab = tab;
            }
        }
    }

    /// Fill a newly opened create dialog once with its suggested name, the next
    /// free colour, and initial timeframe from the focused chart's interval.
    pub fn fill_create(&mut self, book: &WorkspaceBook, focused_interval_ms: Option<i64>) {
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        if dialog.colour.is_some() {
            return;
        }
        dialog.name = match dialog.mode {
            NameDialogMode::SaveAsNew => book.suggested_name(book.state_of(dialog.tab).0, 2),
            NameDialogMode::New => book.suggested_name("Workspace", book.list().len() + 1),
            NameDialogMode::Rename { .. } => return,
        };
        dialog.colour = Some(
            quantick_stores::workspaces::palette::choosing(book, None)
                .current
                .key(),
        );
        let mut creation = quantick_workspace::workspace_book::WorkspaceCreation::default();
        if let Some(ms) = focused_interval_ms.and_then(|ms| u64::try_from(ms).ok()) {
            creation.timeframe_ms = ms;
        }
        dialog.creation = creation;
    }

    /// The window presenting `presented` (`None` on Home) holds `window`'s
    /// tabs. A menu open on one of them that is no longer the one presented
    /// closes, so it never pops back open when its tab returns. A menu on
    /// another window's tab is that window's business.
    pub fn follow_window(&mut self, presented: Option<u64>, window: &[u64]) {
        if let Some(open) = self.chip_menu
            && window.contains(&open)
            && presented != Some(open)
        {
            self.close_chip_menu();
        }
    }

    /// One frame of the cell in the window presenting `tab` among `window`'s
    /// tabs; `shown` is false on Home, where the cell is absent. A click or
    /// the shortcut (`toggled`) counts only where the cell stands. Answers
    /// whether the menu is open on `tab`.
    pub fn follow_cell(&mut self, tab: u64, shown: bool, window: &[u64], toggled: bool) -> bool {
        if shown && std::mem::take(&mut self.staged) && self.chip_menu.is_some() {
            self.chip_menu = Some(tab);
        }
        self.follow_window(shown.then_some(tab), window);
        if shown && toggled {
            self.toggle_chip_menu(tab);
        }
        self.chip_menu_on(tab)
    }

    /// Whether the menu is open on `tab`.
    #[must_use]
    pub fn chip_menu_on(&self, tab: u64) -> bool {
        self.chip_menu == Some(tab)
    }

    fn open_dialog(&mut self, tab: u64, mode: NameDialogMode, name: String) {
        self.dialog = Some(NameDialog {
            tab,
            mode,
            name,
            refusal: None,
            wants_focus: true,
            colour: None,
            palette: ColourPopover::default(),
            creation: Default::default(),
        });
    }

    /// Open a create dialog where `command` asks for one: Save as, New, or a
    /// Save of a tab on `Default`, which saves only as a new workspace,
    /// pressed or answering a close or switch prompt (which it cancels).
    /// Answers whether one opened, for its name and colour to be filled.
    pub fn open_create(
        &mut self,
        command: &WorkspaceCommand,
        tab: u64,
        book: Option<&WorkspaceBook>,
    ) -> bool {
        let on_default = |workspace: &str| workspace == DEFAULT_WORKSPACE;
        let answered = match command {
            WorkspaceCommand::AnswerClose(CloseAnswer::Save) => self
                .close
                .question()
                .filter(|asked| on_default(&asked.workspace))
                .map(|asked| asked.tab),
            WorkspaceCommand::AnswerSwitch(SwitchAnswer::Save) => self
                .switch
                .question()
                .filter(|asked| on_default(&asked.workspace))
                .map(|asked| asked.tab),
            _ => None,
        };
        if let Some(asked) = answered {
            self.close.answer(CloseAnswer::Cancel);
            self.switch.answer(SwitchAnswer::Cancel);
            self.open_save_as(asked);
            return true;
        }
        match command {
            WorkspaceCommand::BeginNew => self.open_new(tab),
            WorkspaceCommand::BeginSaveAs => self.open_save_as(tab),
            WorkspaceCommand::SaveTo
                if book.is_some_and(|book| on_default(book.tab_workspace(tab))) =>
            {
                self.open_save_as(tab);
            }
            _ => return false,
        }
        true
    }

    pub fn open_save_as(&mut self, tab: u64) {
        self.open_dialog(tab, NameDialogMode::SaveAsNew, String::new());
    }

    /// Asks the new workspace's name first; Esc closes it with nothing made.
    pub fn open_new(&mut self, tab: u64) {
        self.open_dialog(tab, NameDialogMode::New, String::new());
    }

    /// Opened on the current name, which is what a rename edits.
    pub fn open_rename(&mut self, tab: u64, from: &str) {
        self.open_dialog(
            tab,
            NameDialogMode::Rename {
                from: from.to_owned(),
            },
            from.to_owned(),
        );
    }

    /// Enter was refused: the dialog stays up, says why and keeps the keyboard.
    pub fn refuse(&mut self, reason: String) {
        if let Some(dialog) = &mut self.dialog {
            dialog.refusal = Some(reason);
            dialog.wants_focus = true;
        }
    }

    pub fn close_dialog(&mut self) {
        self.dialog = None;
    }
}

/// New uses its live custom draft. Save as uses the last applied swatch.
#[must_use]
pub fn chosen(dialog: &NameDialog) -> Option<WorkspaceColour> {
    if dialog.mode == NameDialogMode::New && dialog.palette.custom {
        return parse_typed_hex(&dialog.palette.hex).map(WorkspaceColour::Custom);
    }
    WorkspaceColour::parse(dialog.colour.as_deref()?)
}

/// The cell's menu's width, in points (designer B): fixed, so nothing in
/// it is measured before it shows.
pub const CHIP_MENU_WIDTH_PT: f32 = 320.0;
/// How far below the capsule the menu hangs, in points.
pub const CHIP_MENU_DROP_PT: f32 = 4.0;
/// What the menu keeps clear of the window's bottom edge, in points.
pub const CHIP_MENU_EDGE_PT: f32 = 8.0;
/// The menu's border, each side, and its corners' radius.
pub const CHIP_MENU_BORDER_PT: f32 = 1.0;
pub const CHIP_MENU_RADIUS_PT: f32 = 6.0;
/// The header block that never scrolls: the current line and its buttons.
pub const CHIP_MENU_HEADER_PT: f32 = 81.0;
/// The WORKSPACES caption over the list.
pub const CHIP_MENU_CAPTION_PT: f32 = 24.0;
/// One workspace row: its name over its summary.
pub const CHIP_MENU_ROW_PT: f32 = 34.0;
/// The list's padding either side and below its last row.
pub const CHIP_MENU_LIST_PAD_PT: f32 = 4.0;
/// The tallest the list draws: nine and a half rows, so the cut row says
/// there is more below.
pub const CHIP_MENU_LIST_MAX_PT: f32 = 323.0;
/// From this many workspaces a filter field stands over the list.
pub const CHIP_MENU_FILTER_FROM: usize = 13;
/// The filter field and the gap under it.
pub const CHIP_MENU_FILTER_PT: f32 = 28.0;
/// The footer block that never scrolls: Autosave, then New and Manage.
pub const CHIP_MENU_FOOTER_PT: f32 = 65.0;
/// The workspace rows the list keeps in view however short the window. Below
/// that the menu overruns the window and is pushed up rather than show none.
pub const CHIP_MENU_MIN_LIST_ROWS: usize = 3;
/// The most workspace rows the window menu's Workspace submenu shows at once.
pub const CHIP_MENU_MAX_LIST_ROWS: usize = 12;
/// The height egui gives a horizontal separator, before the gap after it.
pub const CHIP_MENU_SEPARATOR_PT: f32 = 6.0;

/// Whether `filter` keeps the workspace `name`: any part of it, whatever
/// its case; an empty filter keeps every name.
#[must_use]
pub fn filter_matches(filter: &str, name: &str) -> bool {
    name.to_lowercase().contains(&filter.trim().to_lowercase())
}

/// A rectangle in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuBounds {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl MenuBounds {
    #[must_use]
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
}

/// The heights the menu's style draws, in points, separators and the frame
/// included: what turns row counts into a height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuMetrics {
    /// One row and the gap after it.
    pub row_pt: f32,
    /// One separator and the gap after it.
    pub separator_pt: f32,
    /// The frame's margins, top and bottom together.
    pub frame_pt: f32,
}

impl MenuMetrics {
    /// From a button's height, the gap between rows and the frame's margins.
    #[must_use]
    pub const fn of(button_pt: f32, gap_pt: f32, margins_pt: f32) -> Self {
        Self {
            row_pt: button_pt + gap_pt,
            separator_pt: CHIP_MENU_SEPARATOR_PT + gap_pt,
            frame_pt: margins_pt,
        }
    }
}

/// The cell's menu's size this frame, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChipMenuLayout {
    pub width: f32,
    /// The filter field stands over the list.
    pub filter: bool,
    /// The list's height, its padding in: the only part that scrolls.
    pub list_height: f32,
    /// Whether the list holds more rows than that height shows.
    pub scrolls: bool,
    /// The whole menu, its border in: over the room below the capsule only
    /// when the window cannot hold [`CHIP_MENU_MIN_LIST_ROWS`] rows.
    pub height: f32,
}

/// The cell's menu on `screen`, hanging below `anchor`, for `workspaces`
/// in all of which the filter shows `shown`: [`CHIP_MENU_WIDTH_PT`] wide or
/// the window's width, and ending [`CHIP_MENU_EDGE_PT`] above the window's
/// bottom, the list shrinking to scroll first; every size in whole points, so
/// the rows, the rules and the border land on pixels.
#[must_use]
pub fn chip_menu_layout(
    screen: MenuBounds,
    anchor: MenuBounds,
    workspaces: usize,
    shown: usize,
) -> ChipMenuLayout {
    let filter = workspaces >= CHIP_MENU_FILTER_FROM;
    let fixed = CHIP_MENU_HEADER_PT
        + CHIP_MENU_CAPTION_PT
        + if filter { CHIP_MENU_FILTER_PT } else { 0.0 }
        + CHIP_MENU_FOOTER_PT
        + 2.0 * CHIP_MENU_BORDER_PT;
    let room = screen.bottom - CHIP_MENU_EDGE_PT - anchor.bottom - CHIP_MENU_DROP_PT;
    let rows = |count: usize| count as f32 * CHIP_MENU_ROW_PT + CHIP_MENU_LIST_PAD_PT;
    let whole = rows(shown);
    let floor = rows(shown.min(CHIP_MENU_MIN_LIST_ROWS));
    let list_height = whole
        .min(CHIP_MENU_LIST_MAX_PT)
        .min((room - fixed).floor())
        .max(floor);
    let window = (screen.right - screen.left - 2.0 * CHIP_MENU_EDGE_PT)
        .max(0.0)
        .floor();
    ChipMenuLayout {
        width: CHIP_MENU_WIDTH_PT.min(window),
        filter,
        list_height,
        scrolls: list_height < whole,
        height: fixed + list_height,
    }
}

/// The height a list of `rows` workspace rows may take in a menu with no
/// anchor to keep below, the `⋮` menu's Workspace submenu: unbounded while
/// [`CHIP_MENU_MAX_LIST_ROWS`] or fewer show whole, that many rows after.
#[must_use]
pub fn list_cap(rows: usize, metrics: MenuMetrics) -> f32 {
    if rows > CHIP_MENU_MAX_LIST_ROWS {
        CHIP_MENU_MAX_LIST_ROWS as f32 * metrics.row_pt
    } else {
        f32::INFINITY
    }
}

#[cfg(test)]
#[path = "workspace_menu_tests.rs"]
mod workspace_menu_tests;
