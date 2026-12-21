//! The tab strip and the `⋮` window menu (§10), and the shortcuts they mirror.
//!
//! A shallow menu for discoverability, never the only path to anything: every
//! entry that has a shortcut shows it, and the constants below are the one
//! place a key is bound. They live here rather than beside the struct
//! because the window menu is their only production reader — the paper
//! shortcuts are re-exported to `super` for the tests that name them.

use super::GatewayPort;
use crate::orderflow_panel as panel;
use crate::surfaces::toast;
use crate::surfaces::{AccessPanelEnv, BorrowedSurfaceEnv, MarketPaletteSurface, ViewContext};
use crate::{chart_layers::shortcuts, tabstrip::TabAction};
use eframe::egui;
use quantick_control::error::ControlError;
use quantick_control_handlers::{canvas, lend::Lend, window_act::Surfaces, window_surface};
use quantick_control_wire::local_invoke::ActionOrigin::Human;
use quantick_control_wire::settings_sections::{DeskAct, SettingsSection};
use quantick_control_wire::windows::REPLAY_BROWSER;
use quantick_engine::civil::TzOffset;
use quantick_session::window_act::WindowAct;
use quantick_session::{close_queue::CloseScope, workspace_menu::WorkspaceCommand};
use quantick_shell_runtime::arrangement_adapter::StripAsk;
use quantick_shell_runtime::metrics::instant_now;
use quantick_shell_runtime::ui_commands::execute;
use quantick_ui_model::market_palette::Intent as PaletteIntent;
use quantick_ui_model::tab_record;
use quantick_workspace::canvas::CanvasCommand;

use super::{ControlWindow, QuantickApp};
pub(super) use commands::MenuCommand;
pub(in crate::app) use menus::{MenuDoor, WindowMenuState};

mod commands;
mod help_window;
mod menus;
mod workspace_dialogs;
mod workspace_rows;

/// Opens the Market Replay browser (§10).
const REPLAY_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::R);
/// Shows/hides the panels dock (§10).
/// `Ctrl+Shift+1` … `Ctrl+Shift+9` apply the layout registry's presets, in
/// table order.
///
/// The keys are listed; which preset each one reaches is not. A preset added
/// to `LAYOUT_PRESETS` gets its shortcut from its position without this array
/// or its dispatch being edited — the same rule the picker and the View menu
/// follow. Nine is what a number row has; `MAX_CANVAS_PANES` keeps the
/// registry far below that.
const LAYOUT_PRESET_KEYS: [egui::Key; 9] = [
    egui::Key::Num1,
    egui::Key::Num2,
    egui::Key::Num3,
    egui::Key::Num4,
    egui::Key::Num5,
    egui::Key::Num6,
    egui::Key::Num7,
    egui::Key::Num8,
    egui::Key::Num9,
];

/// The shortcut that reaches the preset at `index` in the registry, if a
/// number key still reaches that far.
fn layout_preset_shortcut(index: usize) -> Option<egui::KeyboardShortcut> {
    LAYOUT_PRESET_KEYS.get(index).map(|key| {
        egui::KeyboardShortcut::new(egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT), *key)
    })
}

/// The shortcut that reaches the layout tab at strip position `index`, if a
/// number key still reaches that far.
fn layout_tab_shortcut(index: usize) -> Option<egui::KeyboardShortcut> {
    LAYOUT_PRESET_KEYS
        .get(index)
        .map(|key| egui::KeyboardShortcut::new(egui::Modifiers::ALT, *key))
}

/// `Ctrl+0` puts the context charts away, or brings them back.
///
/// The number row's own zero, near `Ctrl+Shift+1..9` for the presets: nine
/// keys choose an arrangement and the tenth dismisses the column that arrangement
/// put beside the heatmap. Without it the only way to collapse was a drag,
/// which a trader working by keyboard cannot make and which WCAG 2.2's
/// dragging rule wants an alternative to besides.
const COLLAPSE_CONTEXT_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::Num0);

const DOCK_SHORTCUT: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT),
    egui::Key::B,
);
/// Folds the focused pane's on-chart indicator legend to its count puck, or
/// opens it back up (see [`crate::indicator_legend`]).
///
/// Ctrl+letter like the dock's own switch above, not the bare `L` the drawing
/// tools answer to: bare letters are the toolbox's namespace, and a chrome
/// switch borrowing one would arm a tool on every trader who learned it there.
const LEGEND_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::L);
/// Saves the desk — the arrangement the next launch opens on.
///
/// Ctrl+Shift+S: Ctrl+S saves the tab's workspace (the capsule's floppy), so
/// a trader who reaches for it out of habit saves the layout they see and
/// never silently redefines what their platform opens on.
const SAVE_WORKSPACE_SHORTCUT: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT),
    egui::Key::S,
);
/// Saves the active tab's edits to its workspace; with none it does nothing.
pub(crate) const SAVE_TO_WORKSPACE_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::S);
/// Opens the status bar cell's workspace menu. Not Alt: Alt is the sell
/// modifier.
const WORKSPACE_MENU_SHORTCUT: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT),
    egui::Key::O,
);
/// Opens the source picker for a new tab (§10).
pub(super) const NEW_TAB_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::T);
/// Shows Home.
pub(super) const HOME_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::Num1);
/// The same, by letter.
pub(super) const HOME_ALT_SHORTCUT: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT),
    egui::Key::H,
);
/// Closes the active tab (§10). Free of any other binding: the chart has no
/// text inputs and no document to "write".
pub(super) const CLOSE_TAB_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::W);
/// Cycles forward through the strip (§10).
pub(super) const NEXT_TAB_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::Tab);
/// See [`NEXT_TAB_SHORTCUT`].
pub(super) const PREVIOUS_TAB_SHORTCUT: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT),
    egui::Key::Tab,
);
/// Simulated buy at market (`docs/ux/paper-trading.md` §9). All the
/// trading hotkeys are Shift+letter and stand down while any text field
/// owns the keyboard — a capital letter typed into a symbol box must
/// never become an order.
pub(super) const PAPER_BUY_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::B);
/// Simulated sell at market.
pub(super) const PAPER_SELL_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::S);
/// Reverse the simulated position.
pub(super) const PAPER_REVERSE_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::R);
/// Flatten: close the position and cancel every working order.
pub(super) const PAPER_FLATTEN_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::F);
/// Cancel every working order without trading.
pub(super) const PAPER_CANCEL_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::X);
/// Trip the kill switch. Not Shift alone, so no trading hotkey slips into it;
/// clearing it has no key (`trade.kill.clear`).
pub(super) const PAPER_KILL_SHORTCUT: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT),
    egui::Key::K,
);
/// Opens the `⋮` window menu. Not `Alt`, which is the sell modifier in CMD
/// trading and the layout switch on `Alt+1…9`.
pub(super) const WINDOW_MENU_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::NONE, egui::Key::F10);
/// Opens the Settings window.
const SETTINGS_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::Comma);

/// A live market a close took goes to Recent with its bar; `+` opens the palette.
pub(super) fn settle_strip(
    palette: &mut MarketPaletteSurface,
    tz: TzOffset,
    (open, closed): StripAsk<crate::shell::EguiShell>,
) {
    if let Some(tab) = closed.filter(|tab| tab.link.replay.is_none()) {
        let now = quantick_shell_runtime::metrics::wall_clock_ms();
        let stamp = quantick_engine::civil::fmt_offset_minute(now, tz);
        let closed = quantick_workspace::market_list::ClosedMarket {
            feed_id: tab.core.feed_id.clone(),
            symbol: tab.core.symbol.clone(),
            at: stamp.get(11..).unwrap_or_default().to_owned(),
            price: tab_record::last_price(&tab.flow_pane),
            bar: tab.flow_pane.series.bar_config(),
            context_bars: tab_record::saved_tab_of(&tab).context_bars,
        };
        palette.update(PaletteIntent::Remember(closed));
    }
    if open {
        palette.update(PaletteIntent::open("", None));
    }
}

/// A shortcut as the chrome prints it, with the one key egui spells out.
pub(super) fn shortcut_text(ctx: &egui::Context, shortcut: &egui::KeyboardShortcut) -> String {
    ctx.format_shortcut(shortcut).replace("Comma", ",")
}

impl QuantickApp {
    /// The two view keys, on a focused flow pane: one side alone, and from
    /// there back beside the other. Consumed whatever the focus, before `Ctrl+T`
    /// and `Ctrl+R` are read: those would match them too. On Home, with no
    /// chart shown, they are consumed and do nothing.
    pub(super) fn read_view_keys(&mut self, ctx: &egui::Context) {
        let chart_shown = !self.chrome.title_bar.surface.is_home();
        if shortcuts::take_view_press(ctx, shortcuts::ORDERFLOW_SETTINGS_SHORTCUT) && chart_shown {
            panel::toggle(self.active_tab_mut());
        }
        let Some(key) = shortcuts::take_view_key(ctx).filter(|_| chart_shown) else {
            return;
        };
        let tab = self.active_tab_mut();
        if tab.focused_side() == crate::pane::PaneSide::Flow
            && let Some(tape) = tab.flow_pane.orderflow.as_mut()
            && let Some(view) = tape.cached_config().live_lane.keyed_view(key)
        {
            tape.set_lane_view(view);
        }
    }

    /// Tab shortcuts (§10): `Ctrl+T` new, `Ctrl+W` close, `Ctrl+Tab` cycle; none under the palette.
    pub(super) fn handle_tab_keys(&mut self, ctx: &egui::Context) {
        self.read_view_keys(ctx);
        let mut keys = super::home_wiring::read_tab_keys(ctx);
        if !self.surfaces.market_palette.model_state.is_open() {
            if std::mem::take(&mut keys.close_tab) && !self.chrome.title_bar.surface.is_home() {
                self.apply_tab_action(TabAction::Close(self.runtime.tabs.active_index()));
            }
            let asked = self.arrangement_adapter().apply_tab_keys(keys);
            settle_strip(&mut self.surfaces.market_palette, self.runtime.tz, asked);
        }
    }

    /// Carry out what the tab strip asked for; a close asks first while the
    /// tab holds unsaved workspace edits.
    pub(super) fn apply_tab_action(&mut self, action: TabAction) {
        if let TabAction::Close(index) = action {
            let tab = (index < self.runtime.tabs.len()).then(|| self.runtime.tabs.id_at(index));
            let close = WorkspaceCommand::Close(CloseScope::Tabs, Vec::from_iter(tab));
            self.workspace_calls().owners().workspace_row(close);
            return;
        }
        let asked = self.arrangement_adapter().apply_tab_action(action);
        settle_strip(&mut self.surfaces.market_palette, self.runtime.tz, asked);
    }

    /// The title strip and its `⋮` menu (§10): a shallow menu for discoverability
    /// and shortcuts, never the only path to anything.
    ///
    /// Two doors, one set of commands: the shortcuts are carried out before
    /// the strip is drawn, so it shows what they did, and whatever the menu
    /// and the tab strip record is carried out once it is drawn.
    pub(super) fn draw_menu_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let mut commands = Vec::new();
        let layout = self.active_tab().canvas.layout;
        let context_column = layout.shows_time() && layout.shows_flow();
        let chart_shown = !self.chrome.title_bar.surface.is_home();
        commands::read_shortcuts(ctx, context_column, chart_shown, &mut commands);
        for command in commands.drain(..) {
            apply_menu_command_on(self, ctx, command);
        }

        self.chrome.title_bar.menu_open = self
            .chrome
            .window_menu
            .opened_from(ctx.viewport_id(), MenuDoor::Kebab);
        self.chrome.title_bar.agent_on = self
            .control
            .control_access
            .as_ref()
            .is_some_and(super::control_host::ControlAccess::is_enabled);
        let action = super::title_bar::draw(
            ui,
            (&self.runtime, &self.config),
            &mut self.chrome.title_bar,
            &mut self.surfaces,
        );
        super::native_windows::apply_tab_action(self, action);
        if std::mem::take(&mut self.chrome.title_bar.kebab_clicked) {
            self.chrome.window_menu.toggle(ctx.viewport_id(), false);
        }
        if std::mem::take(&mut self.chrome.title_bar.agent_clicked) {
            commands.push(MenuCommand::settings(SettingsSection::AgentAccess));
        }
        super::chrome::menu_bar::draw(self, ctx, &mut commands);
        help_window::show(self, ctx);
        self.chrome.window_menu.dialog_rows = workspace_dialogs::dialogs(self, ctx, &mut commands);
        // The close or switch prompt: an answer settles its tab, an exit's last answer closes the app.
        let focused = self.runtime.tabs.windows().focused();
        let menu = &self.chrome.window_menu.tab_workspace;
        if let Some(answer) = super::native_windows::prompt_answer(focused, menu, ctx) {
            apply_menu_command_on(self, ctx, MenuCommand::Workspace(answer));
            let queue = &mut self.chrome.window_menu.tab_workspace.close;
            self.presentation.native.exit_when_settled(queue, ctx);
        }
        for command in commands {
            apply_menu_command_on(self, ctx, command);
        }
        self.surfaces.draw_slot_unscoped_with_env(
            quantick_ui_model::Slot::MenuDialogs,
            &mut ViewContext { ctx, ui: None },
            Some(&mut BorrowedSurfaceEnv::Access(AccessPanelEnv {
                access: self.control.control_access.as_mut().map(|a| a as _),
            })),
        );
    }
}

pub(in crate::app) fn menu_shortcuts(
    ctx: &egui::Context,
) -> Vec<(quantick_ui_model::chrome_menu_bar::Shortcut, String)> {
    use quantick_control_wire::window_menu::RowId;
    use quantick_ui_model::chrome_menu_bar::Shortcut;
    [
        RowId::SaveToWorkspace,
        RowId::SaveDesk,
        RowId::TogglePanels,
        RowId::Settings,
    ]
    .into_iter()
    .map(Shortcut::Row)
    .chain([Shortcut::Window(REPLAY_BROWSER)])
    .chain(
        (0..LAYOUT_PRESET_KEYS.len())
            .flat_map(|index| [Shortcut::Layout(index), Shortcut::Preset(index)]),
    )
    .chain([Shortcut::Context, Shortcut::Legend])
    .filter_map(|key| menu_shortcut(ctx, key).map(|text| (key, text)))
    .collect()
}
pub(crate) fn menu_shortcut(
    ctx: &egui::Context,
    shortcut: quantick_ui_model::chrome_menu_bar::Shortcut,
) -> Option<String> {
    use quantick_control_wire::window_menu::RowId;
    use quantick_ui_model::chrome_menu_bar::Shortcut;
    let binding = match shortcut {
        Shortcut::Row(RowId::SaveToWorkspace) => SAVE_TO_WORKSPACE_SHORTCUT,
        Shortcut::Row(RowId::SaveDesk) => SAVE_WORKSPACE_SHORTCUT,
        Shortcut::Row(RowId::TogglePanels) => DOCK_SHORTCUT,
        Shortcut::Row(RowId::Settings) => SETTINGS_SHORTCUT,
        Shortcut::Window(REPLAY_BROWSER) => REPLAY_SHORTCUT,
        Shortcut::Row(_) | Shortcut::Window(_) => return None,
        Shortcut::Layout(index) => layout_tab_shortcut(index)?,
        Shortcut::Preset(index) => layout_preset_shortcut(index)?,
        Shortcut::Context => COLLAPSE_CONTEXT_SHORTCUT,
        Shortcut::Legend => LEGEND_SHORTCUT,
    };
    Some(shortcut_text(ctx, &binding))
}

/// The capsule's workspace name: a click, or Ctrl+Shift+O from anywhere in
/// the window, opens its menu below the name on this window's tab. A torn-off
/// window's capsule reaches its own tab and no other.
pub(super) fn workspace_cell(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    cell: Option<egui::Rect>,
    clicked: bool,
) {
    let (tab, window) = (
        app.runtime.tabs.active_id(),
        app.runtime.tabs.presented_window_ids(),
    );
    let pressed = ctx.input_mut(|input| input.consume_shortcut(&WORKSPACE_MENU_SHORTCUT));
    let mut menu = std::mem::take(&mut app.chrome.window_menu.tab_workspace);
    let mut cache = std::mem::take(&mut app.chrome.window_menu.cell_cache);
    let open = menu.follow_cell(tab, cell.is_some(), &window, clicked || pressed);
    let mut commands = Vec::new();
    let drawn = cell.filter(|_| open).map(|cell| {
        let keys = shortcut_text(ctx, &SAVE_TO_WORKSPACE_SHORTCUT);
        let rows = (&mut menu, &mut cache);
        workspace_rows::chip_menu(app, ctx, cell, rows, keys, &mut commands)
    });
    app.chrome.window_menu.tab_workspace = menu;
    app.chrome.window_menu.cell_cache = cache;
    for command in commands {
        apply_menu_command_on(app, ctx, command);
    }
    app.chrome.window_menu.cell_rows = drawn.unwrap_or_default();
}

/// One window act as the trader's hand: its call when one is made, else the owner.
pub(super) fn window_call(window: &mut ControlWindow, act: WindowAct) -> Result<(), ControlError> {
    match window_surface::by_hand(act) {
        Ok(c) => window
            .control_action(c.id, c.version, Human, c.input)
            .map(drop),
        Err(act) => {
            Lend::<Surfaces>::lend(window).act(act);
            Ok(())
        }
    }
}

/// A toolbar button's UI command or window act, run as the trader's hand;
/// whether the button was one.
pub(super) fn toolbar_hand(
    window: &mut ControlWindow,
    action: crate::toolbar::ToolbarAction,
) -> bool {
    if let Some(command) = action.ui_command() {
        _ = execute(window, command);
        return true;
    }
    (action.window_act())
        .map(|act| _ = window_call(window, act))
        .is_some()
}

/// One canvas command as the trader's hand: its call when one is made, else the owner.
pub(super) fn canvas_call(
    window: &mut ControlWindow,
    cmd: CanvasCommand,
) -> Result<(), ControlError> {
    match canvas::by_hand(cmd) {
        Ok(c) => window
            .control_action(c.id, c.version, Human, c.input)
            .map(drop),
        Err(cmd) => canvas::act_on_canvas(window, cmd).map(drop),
    }
}

/// Carry out one command a menu entry or shortcut recorded: a [`UiCommand`]
/// through its named call's port, the rest through the ports their calls take.
pub(super) fn apply_menu_command_on(app: &mut QuantickApp, ctx: &egui::Context, ask: MenuCommand) {
    if ask.needs_chart() && app.chrome.title_bar.surface.is_home() {
        return;
    }
    let viewport = ctx.viewport_id();
    // Settings and Help open on the window that asked.
    use quantick_session::window_act::WindowAct::Open;
    let help = |id: &&str| quantick_ui_model::chrome_menu_bar::HELP_PAGES.contains(id);
    if matches!(&ask, MenuCommand::Window(Open(id)) if help(id))
        || matches!(ask, MenuCommand::Desk(DeskAct::OpenSettings(_)))
    {
        app.chrome.window_menu.windows_viewport = Some(viewport);
    }
    let window = app as &mut ControlWindow;
    let refused = match ask {
        MenuCommand::Ui(command) => execute(window, command).err(),
        MenuCommand::Window(act) => window_call(window, act).err(),
        MenuCommand::Invoke(c) => window.control_action(c.id, c.version, Human, c.input).err(),
        MenuCommand::Workspace(row) => {
            app.workspace_calls().owners().workspace_row(row);
            None
        }
        MenuCommand::ToggleLayer(layer) => {
            let (reads, style) = (window.tab_reads(), window.chrome_reads().style());
            let index = reads.active_tab_index();
            let tab = &reads.tabs()[index];
            let (pane, side) = (tab.focused_pane(), tab.focused_side());
            let blocked = pane.layer_blocked(layer, tab.capabilities(reads.config()));
            if blocked.is_none() {
                let visible = !pane.layer_visible(layer, style);
                window.layers().set_visible(index, side, layer, visible);
            }
            None
        }
        MenuCommand::SwitchLayoutIndex(index) => {
            let switched = window.workspace_calls().layout().switch_layout_index(index);
            switched
                .err()
                .map(|error| ControlError::invalid_request(error.to_string()))
        }
        MenuCommand::Strip(action) => {
            window.workspace_calls().layout().apply_strip_action(action);
            None
        }
        MenuCommand::TakeMark => {
            window.take_mark(None);
            None
        }
        MenuCommand::Desk(act) => quantick_control_handlers::desk::desk_act(window, act).err(),
        MenuCommand::ToggleWindowMenu => {
            app.chrome.window_menu.toggle(viewport, true);
            None
        }
    };
    if let Some(error) = refused {
        toast::note(&mut app.surfaces.toast, error.message, instant_now());
    }
}
