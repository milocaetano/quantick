//! What the window menu and its shortcuts ask the window to do.
//!
//! The menus and the keyboard are two doors onto one set of commands: each
//! view records a [`MenuCommand`] instead of reaching into the window, and
//! [`super::apply_menu_command_on`] carries them out in the order they were
//! recorded. Most are named calls run as the trader's hand, so a click and an
//! agent reach the same handler.

use std::path::PathBuf;

use eframe::egui;
use quantick_control_handlers::{desk, trade, trade_kill, trade_position};
use quantick_control_wire::command::Invoke;
use quantick_control_wire::settings_sections::SettingsSection;
use quantick_control_wire::workspace::apply_preset;
use quantick_session::window_act::WindowAct;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_shell_runtime::layout_adapter::open_strip_call;

use crate::layout_strip::StripAction;
use crate::surfaces::Surfaces;
use crate::widgets::{hold_keys, release_keys};
use quantick_layers::ChartLayer;

use super::order_keys::{hear_order_keys, take_order_press};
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
    /// Open this desk file over the live cockpit. No call: an agent is refused
    /// an arbitrary file.
    OpenRecentDesk(PathBuf),
    /// Show where the desk is kept, in the system file manager. No call: an
    /// agent is refused starting a process.
    RevealDesk,
    /// `F10`: open or close the `⋮` window menu.
    ToggleWindowMenu,
}

impl MenuCommand {
    pub(in crate::app) const fn window(act: WindowAct) -> Self {
        Self::Window(act)
    }

    pub(in crate::app) fn settings(section: SettingsSection) -> Self {
        Self::Invoke(desk::open_settings(section))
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
/// keys did. Nothing else in the window depends on them. Under a close or switch
/// `prompt` only the trading keys are read, unless a surface has the keys.
pub(super) fn read_shortcuts(
    ctx: &egui::Context,
    prompt: Option<&mut Surfaces>,
    context_column: bool,
    chart_on_screen: bool,
    commands: &mut Vec<MenuCommand>,
) {
    hear_order_keys(ctx);
    // First, so a surface that leaves the kill switch key in the frame, as
    // the script source does, never reads as one that took no key.
    let kill = ctx.input_mut(|input| input.consume_shortcut(&PAPER_KILL_SHORTCUT));
    let trip = || MenuCommand::Invoke(trade_kill::trip());
    let prompted = prompt.is_some();
    if prompt.is_some_and(|surfaces| surface_has_keys(surfaces, ctx)) {
        commands.extend(kill.then(trip));
        return;
    }
    let pressed =
        |shortcut: &egui::KeyboardShortcut| ctx.input_mut(|input| input.consume_shortcut(shortcut));
    let menu = pressed(&WINDOW_MENU_SHORTCUT);
    commands.extend(menu.then_some(MenuCommand::ToggleWindowMenu));
    let settings = pressed(&SETTINGS_SHORTCUT);
    commands.extend(settings.then(|| MenuCommand::settings(SettingsSection::Display)));
    let mut read = |shortcut, command| commands.extend(pressed(shortcut).then_some(command));
    let replay = WindowAct::Open(quantick_control_wire::windows::REPLAY_BROWSER);
    read(&REPLAY_SHORTCUT, MenuCommand::window(replay));
    read(&DOCK_SHORTCUT, MenuCommand::window(WindowAct::ToggleDock));
    if chart_on_screen && !ctx.egui_wants_keyboard_input() {
        for layer in [ChartLayer::Bubbles, ChartLayer::Footprint] {
            let binding = crate::chart_layers::shortcuts::binding(layer);
            let toggle = binding.is_some_and(|shortcut| pressed(&shortcut));
            commands.extend(toggle.then_some(MenuCommand::ToggleLayer(layer)));
        }
    }
    let collapse = chart_on_screen && context_column && pressed(&COLLAPSE_CONTEXT_SHORTCUT);
    commands.extend(collapse.then_some(MenuCommand::ToggleContextCharts));
    // Layout by number: the same `tab::layout::pick` the picker and the menu call.
    for (index, preset) in crate::canvas_layout::LAYOUT_PRESETS.iter().enumerate() {
        let Some(shortcut) = layout_preset_shortcut(index) else {
            break;
        };
        let picked = chart_on_screen && pressed(&shortcut);
        commands.extend(picked.then(|| MenuCommand::Invoke(apply_preset(preset.id))));
    }
    // Layout tabs by number: `Alt+1..9`, beside `Ctrl+Shift+1..9` for the
    // presets — one row of keys, two things a trader switches by number.
    // Not while a text field has the keyboard — a rename box, a note,
    // the ticket — where Alt+1 is text, not a switch.
    let typing = ctx.memory(|memory| memory.focused().is_some());
    for index in 0..LAYOUT_PRESET_KEYS.len() {
        let Some(shortcut) = layout_tab_shortcut(index) else {
            break;
        };
        let picked = chart_on_screen && !typing && pressed(&shortcut);
        commands.extend(picked.then_some(MenuCommand::SwitchLayoutIndex(index)));
    }
    let strip = chart_on_screen && !typing && pressed(&LAYOUT_STRIP_SHORTCUT);
    commands.extend(strip.then(|| MenuCommand::Invoke(open_strip_call())));
    let legend = chart_on_screen && pressed(&LEGEND_SHORTCUT);
    commands.extend(legend.then(|| MenuCommand::window(WindowAct::ToggleLegend)));
    let mark = pressed(&crate::surfaces::access_panel::MARK_SHORTCUT);
    commands.extend(mark.then_some(MenuCommand::TakeMark));
    let save = pressed(&SAVE_WORKSPACE_SHORTCUT);
    commands.extend(save.then(|| MenuCommand::Invoke(desk::save())));
    // After the desk's Ctrl+Shift+S: a logical match ignores an extra Shift.
    let save_to = chart_on_screen && pressed(&SAVE_TO_WORKSPACE_SHORTCUT);
    commands.extend(save_to.then_some(MenuCommand::Workspace(WorkspaceCommand::SaveTo)));
    if prompted {
        commands.clear();
    }
    commands.extend(kill.then(trip));
    // Trading hotkeys, swallowed only while no text field owns the
    // keyboard. Market entries use the ticket's quantity and offsets,
    // exactly like the toolbar buttons they twin. A held key sends once,
    // but cancelling, which only reduces risk, still repeats.
    if chart_on_screen && !ctx.egui_wants_keyboard_input() {
        let market = trade::market_by_ticket;
        for (shortcut, call) in [
            (PAPER_BUY_SHORTCUT, market(quantick_engine::Side::Buy)),
            (PAPER_SELL_SHORTCUT, market(quantick_engine::Side::Sell)),
            (PAPER_REVERSE_SHORTCUT, trade::reverse()),
            (PAPER_FLATTEN_SHORTCUT, trade::flatten()),
        ] {
            let sends = take_order_press(ctx, &shortcut);
            commands.extend(sends.then_some(MenuCommand::Trade(call)));
        }
        let cancel = pressed(&PAPER_CANCEL_SHORTCUT);
        commands.extend(cancel.then(|| MenuCommand::Trade(trade_position::cancel_all())));
    }
}

/// Whether a surface takes this pass's keys when no prompt is up; they stay in `ctx`.
fn surface_has_keys(surfaces: &mut Surfaces, ctx: &egui::Context) -> bool {
    let keys = hold_keys(ctx);
    release_keys(ctx, keys.clone());
    surfaces.capture_keyboard(ctx);
    let taken = hold_keys(ctx).0.is_empty();
    // Nothing is left to take now, so each surface lets its hold go.
    surfaces.capture_keyboard(ctx);
    release_keys(ctx, keys);
    taken
}
