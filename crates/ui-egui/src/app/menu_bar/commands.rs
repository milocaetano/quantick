//! What the window menu and its shortcuts ask the window to do.
//!
//! The menus and the keyboard are two doors onto one set of commands: each
//! view records a [`MenuCommand`] instead of reaching into the window, and
//! [`super::apply_menu_command_on`] carries them out in the order they were
//! recorded. Most are named calls run as the trader's hand, so a click and an
//! agent reach the same handler.

use eframe::egui;
use quantick_control_handlers::{trade, trade_kill, trade_position};
use quantick_control_wire::command::Invoke;
use quantick_control_wire::settings_sections::{DeskAct, SettingsSection};
use quantick_control_wire::workspace::apply_preset;
use quantick_session::window_act::WindowAct;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_shell_runtime::layout_adapter::open_strip_call;

use crate::layout_strip::StripAction;
use quantick_layers::ChartLayer;

use super::{
    COLLAPSE_CONTEXT_SHORTCUT, DOCK_SHORTCUT, LAYOUT_PRESET_KEYS, LEGEND_SHORTCUT,
    PAPER_BUY_SHORTCUT, PAPER_CANCEL_SHORTCUT, PAPER_FLATTEN_SHORTCUT, PAPER_KILL_SHORTCUT,
    PAPER_REVERSE_SHORTCUT, PAPER_SELL_SHORTCUT, REPLAY_SHORTCUT, SAVE_TO_WORKSPACE_SHORTCUT,
    SAVE_WORKSPACE_SHORTCUT, SETTINGS_SHORTCUT, WINDOW_MENU_SHORTCUT, layout_preset_shortcut,
    layout_tab_shortcut,
};

/// Opens the layout strip over the focused chart, beside `Alt+1..9`.
const LAYOUT_STRIP_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::ALT, egui::Key::Num0);

/// One thing a menu entry or shortcut asked for. A new one is a named call sent
/// as [`MenuCommand::Invoke`]; the others read the window first, or act on it.
#[derive(Debug)]
pub(in crate::app) enum MenuCommand {
    /// A trade on the chart on screen, as the trader's hand: the desk toasts
    /// its own refusals, so the answer is dropped.
    Trade(Invoke),
    Window(WindowAct),
    /// The named call itself, run as the trader's hand.
    Invoke(quantick_control_wire::command::Invoke),
    /// A workspace row, carried out by the trader's hand.
    Workspace(WorkspaceCommand),
    /// `layers.visibility.set`: flip it on the focused pane, unless blocked.
    ToggleLayer(ChartLayer),
    /// `layout.pane.collapse` or `.expand`, by how the canvas stands.
    ToggleContextCharts,
    /// `layout.tab.switch` to the layout at this strip position.
    SwitchLayoutIndex(usize),
    /// `layout.tab.switch`, `.create`, `.rename`; a delete has no call.
    Strip(StripAction),
    /// `attention.mark.create`.
    TakeMark,
    Desk(DeskAct),
    /// `F10`: open or close the `⋮` window menu.
    ToggleWindowMenu,
}

impl MenuCommand {
    pub(in crate::app) const fn window(act: WindowAct) -> Self {
        Self::Window(act)
    }

    pub(in crate::app) const fn settings(section: SettingsSection) -> Self {
        Self::Desk(DeskAct::OpenSettings(section))
    }

    /// Whether this changes or trades the chart on screen, so means nothing
    /// while Home hides it. Tabs, replay browsing and the window's own chrome
    /// are not the chart's, nor the kill switch, which reaches every chart.
    pub(in crate::app) fn needs_chart(&self) -> bool {
        use WindowAct::{CloseReplay, ToggleLegend};
        matches!(
            self,
            Self::ToggleLayer(_)
                | Self::SwitchLayoutIndex(_)
                | Self::Strip(_)
                | Self::ToggleContextCharts
                | Self::Window(CloseReplay | ToggleLegend)
                | Self::Trade(_)
        ) || matches!(self, Self::Invoke(call) if call.id == quantick_control_wire::orderflow_settings::OPEN_CAPABILITY_ID || quantick_control_wire::workspace::REARRANGES.contains(&call.id))
    }
}

/// The menu shortcuts pressed this frame, as commands, in the order they
/// are consumed.
///
/// `context_column` is whether the active layout carves a context column
/// *beside* the flow pane — the same condition the View menu's entry is
/// gated on. Ungated, `Ctrl+0` on the Flow or Timeframe layout set a flag
/// nothing drew — and swallowed the key besides, so egui's own "reset zoom"
/// never ran.
///
/// `chart_on_screen` is false while Home covers the canvas: what would change a
/// chart or trade from it stands down, because a trader cannot see what those
/// keys did. Nothing else in the window depends on them.
pub(super) fn read_shortcuts(
    ctx: &egui::Context,
    context_column: bool,
    chart_on_screen: bool,
    commands: &mut Vec<MenuCommand>,
) {
    let pressed =
        |shortcut: &egui::KeyboardShortcut| ctx.input_mut(|input| input.consume_shortcut(shortcut));
    if pressed(&WINDOW_MENU_SHORTCUT) {
        commands.push(MenuCommand::ToggleWindowMenu);
    }
    if pressed(&SETTINGS_SHORTCUT) {
        commands.push(MenuCommand::settings(SettingsSection::Display));
    }
    if pressed(&REPLAY_SHORTCUT) {
        let replay = quantick_control_wire::windows::REPLAY_BROWSER;
        commands.push(MenuCommand::window(WindowAct::Open(replay)));
    }
    if pressed(&DOCK_SHORTCUT) {
        commands.push(MenuCommand::window(WindowAct::ToggleDock));
    }
    if chart_on_screen && !ctx.egui_wants_keyboard_input() {
        for layer in [ChartLayer::Bubbles, ChartLayer::Footprint] {
            if let Some(shortcut) = crate::chart_layers::shortcuts::binding(layer)
                && pressed(&shortcut)
            {
                commands.push(MenuCommand::ToggleLayer(layer));
            }
        }
    }
    if chart_on_screen && context_column && pressed(&COLLAPSE_CONTEXT_SHORTCUT) {
        commands.push(MenuCommand::ToggleContextCharts);
    }
    // Layout by number, straight off the registry. The same
    // `tab::layout::pick` the picker and the menu call — three doors,
    // one room.
    for (index, preset) in crate::canvas_layout::LAYOUT_PRESETS.iter().enumerate() {
        if chart_on_screen && layout_preset_shortcut(index).is_some_and(|key| pressed(&key)) {
            commands.push(MenuCommand::Invoke(apply_preset(preset.id)));
        }
    }
    // Layout tabs by number: `Alt+1..9`, beside `Ctrl+Shift+1..9` for the
    // presets — one row of keys, two things a trader switches by number.
    // Not while a text field has the keyboard — a rename box, a note,
    // the ticket — where Alt+1 is text, not a switch.
    let typing = ctx.memory(|memory| memory.focused().is_some());
    for index in 0..LAYOUT_PRESET_KEYS.len() {
        let asked = || layout_tab_shortcut(index).is_some_and(|key| pressed(&key));
        if chart_on_screen && !typing && asked() {
            commands.push(MenuCommand::SwitchLayoutIndex(index));
        }
    }
    if chart_on_screen && !typing && pressed(&LAYOUT_STRIP_SHORTCUT) {
        commands.push(MenuCommand::Invoke(open_strip_call()));
    }
    if chart_on_screen && pressed(&LEGEND_SHORTCUT) {
        commands.push(MenuCommand::window(WindowAct::ToggleLegend));
    }
    if pressed(&crate::surfaces::access_panel::MARK_SHORTCUT) {
        commands.push(MenuCommand::TakeMark);
    }
    if pressed(&SAVE_WORKSPACE_SHORTCUT) {
        commands.push(MenuCommand::Desk(DeskAct::Save("shortcut")));
    }
    // After the desk's Ctrl+Shift+S: a logical match ignores an extra Shift.
    if chart_on_screen && pressed(&SAVE_TO_WORKSPACE_SHORTCUT) {
        commands.push(MenuCommand::Workspace(WorkspaceCommand::SaveTo));
    }
    if pressed(&PAPER_KILL_SHORTCUT) {
        commands.push(MenuCommand::Invoke(trade_kill::trip()));
    }
    // Trading hotkeys, swallowed only while no text field owns the
    // keyboard. Market entries use the ticket's quantity and offsets,
    // exactly like the toolbar buttons they twin.
    if chart_on_screen && !ctx.egui_wants_keyboard_input() {
        let market = trade::market_by_ticket;
        for (shortcut, call) in [
            (PAPER_BUY_SHORTCUT, market(quantick_engine::Side::Buy)),
            (PAPER_SELL_SHORTCUT, market(quantick_engine::Side::Sell)),
            (PAPER_REVERSE_SHORTCUT, trade::reverse()),
            (PAPER_FLATTEN_SHORTCUT, trade::flatten()),
            (PAPER_CANCEL_SHORTCUT, trade_position::cancel_all()),
        ] {
            if pressed(&shortcut) {
                commands.push(MenuCommand::Trade(call));
            }
        }
    }
}
