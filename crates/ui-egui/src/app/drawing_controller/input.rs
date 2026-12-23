//! Drawing input: egui keyboard intent and chrome responses share the same
//! drawing-store mutations, undo, clipboard and confirmation state. Rendering
//! and geometry assembly remain separate; neither input path owns a pane.
use super::{DrawingAccess, DrawingControllerAccess, DrawingEffects};
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::toolrail::ToolRail;
use crate::toolrail::ToolRailExt as _;
use eframe::egui;
use quantick_chart_interaction::drawing_commands::{DrawingKeyPress, KeyAct};
use quantick_shell_runtime::metrics::instant_now;
use quantick_ui_model::drawing_chrome::{PasteChord, PasteKeys};
use std::time::Instant;
/// Ctrl/Cmd+V or Shift+Insert; [`PasteChord`] owns which frame pastes.
fn paste_keys(input: &egui::InputState) -> PasteKeys {
    let any = |wanted: fn(&egui::Event) -> bool| input.events.iter().any(wanted);
    PasteKeys {
        event: any(|event| matches!(event, egui::Event::Paste(_))),
        command: input.modifiers.command,
        shift: input.modifiers.shift,
        v_pressed: input.key_pressed(egui::Key::V),
        v_released: input.key_released(egui::Key::V),
        insert_pressed: input.key_pressed(egui::Key::Insert),
        insert_released: input.key_released(egui::Key::Insert),
        focus_changed: any(|event| matches!(event, egui::Event::WindowFocused(_))),
    }
}
fn read_keys(ctx: &egui::Context, paste_chord: &mut PasteChord) -> DrawingKeyPress {
    let held = crate::popup::escape_held(ctx);
    ctx.input(|input| {
        let pressed = |key| input.key_pressed(key);
        DrawingKeyPress {
            command: input.modifiers.command,
            shift: input.modifiers.shift,
            alt: input.modifiers.alt,
            escape: !held && pressed(egui::Key::Escape),
            delete: pressed(egui::Key::Delete),
            backspace: pressed(egui::Key::Backspace),
            z: pressed(egui::Key::Z),
            y: pressed(egui::Key::Y),
            l: pressed(egui::Key::L),
            h: pressed(egui::Key::H),
            d: pressed(egui::Key::D),
            c: pressed(egui::Key::C),
            copy_event: input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Copy)),
            paste: paste_chord.observe(paste_keys(input)),
            left: pressed(egui::Key::ArrowLeft),
            right: pressed(egui::Key::ArrowRight),
            up: pressed(egui::Key::ArrowUp),
            down: pressed(egui::Key::ArrowDown),
        }
    })
}

impl DrawingControllerAccess<'_> {
    /// Under the close/switch prompt the keys are the prompt's; the paste
    /// gesture still sees them, so a plain V press is never missed.
    pub(crate) fn observe_paste_keys(&mut self, ctx: &egui::Context) {
        ctx.input(|input| self.paste_chord.observe(paste_keys(input)));
    }
    /// The drawing keys, read before any panel draws. A widget holding the
    /// keyboard keeps them all; Del and Backspace with the pointer on the
    /// dock (`pointer_on_dock`) are the dock's — the Trades ledger deletes a
    /// session with Del there — and never delete the selected drawing too.
    pub(crate) fn handle_drawing_keys(
        &mut self,
        host: &mut DrawingAccess<'_>,
        tools: &mut ToolRail,
        alerts: &mut dyn quantick_alerts::delivery::AlertSink,
        ctx: &egui::Context,
        now: Instant,
        pointer_on_dock: bool,
    ) -> DrawingEffects {
        let mut effects = DrawingEffects::default();
        // Read before the gate: a paste gesture begun in a text field must
        // not paste on the chart when its key comes up.
        let keys = read_keys(ctx, self.paste_chord);
        if ctx.memory(|memory| memory.focused().is_some()) {
            return effects;
        }
        let drafting = host.drawings().draft().is_some();
        for act in
            quantick_chart_interaction::drawing_commands::plan(&keys, drafting, pointer_on_dock)
        {
            match act {
                KeyAct::CancelLayer => {
                    effects.cancel_history |= self.cancel_one_layer(ctx, host, tools)
                }
                KeyAct::StepBackDraft => drop(host.update(DrawingIntent::StepBackDraft)),
                KeyAct::DeleteSelected => self.request_delete_selected(host, &mut effects, now),
                // Undoing a rectangle's placement takes its drawing away from
                // any armed instance without passing through the removal
                // funnel; the sweep `update` runs keeps a resting bot order
                // from outliving its badge (redo, and delete-all, share it).
                KeyAct::Undo => drop(host.update(DrawingIntent::Undo)),
                KeyAct::Redo => drop(host.update(DrawingIntent::Redo)),
                KeyAct::ToggleLock => drop(host.update(DrawingIntent::ToggleLockSelected)),
                KeyAct::ToggleHide => drop(host.update(DrawingIntent::ToggleHideSelected)),
                KeyAct::Duplicate => self.duplicate_selected_drawing(host, &mut effects, alerts),
                KeyAct::Copy => self.copy_selected(host, &mut effects),
                KeyAct::Paste => {
                    if host.paste_ready()
                        && let Some((drawing, count)) = self.chrome.edit().next_drawing_paste()
                    {
                        host.paste(&drawing, DUPLICATE_OFFSET_BARS * count as f32);
                    }
                }
                KeyAct::Nudge { bars, px } => nudge_selected(host, bars, px),
            }
        }
        effects
    }

    /// Cancel one layer; whether it was the history run, which the caller cancels.
    fn cancel_one_layer(
        &mut self,
        ctx: &egui::Context,
        host: &mut DrawingAccess<'_>,
        tools: &mut ToolRail,
    ) -> bool {
        use quantick_chart_interaction::drawing_commands::{EscapeLayer, consume_escape};
        consume_escape(|layer| match layer {
            EscapeLayer::Rail => tools.drag_active(),
            EscapeLayer::Paper => host.cancel_paper(),
            EscapeLayer::Confirmation => {
                let pending = self.chrome.delete_confirm();
                if pending {
                    self.chrome.edit().set_delete_confirm(false);
                }
                // Any other question keeps its own Esc: the ladder stops here.
                pending || crate::widgets::confirm_pending(ctx)
            }
            EscapeLayer::QuickRange => {
                let (mut quick, tab) = (self.chrome.quick_range(), host.target().0);
                quick.owner().is_some_and(|range| range.tab == tab) && quick.dismiss()
            }
            EscapeLayer::InlineText => {
                let editing = self.chrome.inline_text_editing().is_some();
                if editing {
                    host.commit_inline(self.chrome);
                }
                editing
            }
            EscapeLayer::Draft => {
                let drafting = host.drawings().draft().is_some();
                if drafting {
                    host.drawings_mut().cancel_draft();
                    tools.put_down();
                }
                drafting
            }
            EscapeLayer::Selection => {
                let selected = host.drawings().selected().is_some();
                if selected {
                    host.drawings_mut().select(None);
                }
                selected
            }
            EscapeLayer::Pointer => tools.put_down(),
            EscapeLayer::HistoryRun => host.history_running(),
        }) == Some(EscapeLayer::HistoryRun)
    }
    fn copy_selected(&mut self, host: &mut DrawingAccess<'_>, effects: &mut DrawingEffects) {
        if let Some(drawing) = host
            .drawings()
            .selected()
            .and_then(|index| host.drawings().items().get(index))
        {
            self.chrome.edit().copy_drawing(drawing);
            effects.note("Drawing copied. Press Ctrl+V to paste.", instant_now());
        }
    }
}

/// Arrows write the same honest chart coordinates a drag does: one bar per
/// horizontal step, one pixel's worth of *that object's own axis* per
/// vertical step. Each press lands as one undo entry. Reading the candles'
/// scale for an object on an indicator band would nudge a CVD level by a
/// quantity of price — a wrong number arriving through the one gesture that
/// exists for precision. Asked of the pane that owns the mark, which for a
/// shared one is not always the focused pane.
fn nudge_selected(host: &mut DrawingAccess<'_>, bars: f32, px: f32) {
    if host.drawings().selected().is_none() {
        return;
    }
    let price_per_px = host.selected_value_per_px().unwrap_or(0.0);
    host.drawings_mut().begin_gesture();
    host.drawings_mut()
        .translate_selected(bars, f64::from(px) * price_per_px);
    // Same rule as the drag: the instants behind the anchors move with
    // them, or the object's shared twin stays behind.
    host.retime_selected();
    host.drawings_mut().commit_gesture();
}

use quantick_drawings::DrawingIntent;
use quantick_ui_model::drawing_chrome::execute::{self, DUPLICATE_OFFSET_BARS, DrawingDesk};
impl DrawingControllerAccess<'_> {
    pub(crate) fn request_delete_selected(
        &mut self,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        now: Instant,
    ) {
        effects.absorb(
            execute::request_delete(&mut self.chrome.model_state, host),
            now,
        );
    }
    pub(crate) fn duplicate_selected_drawing(
        &mut self,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        alerts: &mut dyn quantick_alerts::delivery::AlertSink,
    ) {
        effects.absorb(execute::duplicate(host, alerts), instant_now());
    }
}
