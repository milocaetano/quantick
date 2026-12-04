//! Drawing input: egui keyboard intent and chrome responses share the same
//! drawing-store mutations, undo, clipboard and confirmation state. Rendering
//! and geometry assembly remain separate; neither input path owns a pane.
use super::{DrawingAccess, DrawingControllerAccess, DrawingEffects};
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::toolrail::ToolRailExt as _;
use crate::toolrail::{Tool, ToolRail};
use eframe::egui;
use quantick_chart_interaction::drawing_commands::{DrawingKeyPress, KeyAct};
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
    ctx.input(|input| {
        let pressed = |key| input.key_pressed(key);
        DrawingKeyPress {
            command: input.modifiers.command,
            shift: input.modifiers.shift,
            alt: input.modifiers.alt,
            escape: pressed(egui::Key::Escape),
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
        alerts: &mut dyn crate::audio::AlertSink,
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
                KeyAct::CancelLayer => self.cancel_one_layer(host, tools),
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
                        && let Some((drawing, count)) = self.chrome.next_drawing_paste()
                    {
                        host.paste(&drawing, DUPLICATE_OFFSET_BARS * count as f32);
                    }
                }
                KeyAct::Nudge { bars, px } => nudge_selected(host, bars, px),
            }
        }
        effects
    }

    fn cancel_one_layer(&mut self, host: &mut DrawingAccess<'_>, tools: &mut ToolRail) {
        use quantick_chart_interaction::drawing_commands::{EscapeLayer, consume_escape};
        consume_escape(|layer| match layer {
            EscapeLayer::Rail => tools.drag_active(),
            EscapeLayer::Paper => host.cancel_paper(),
            EscapeLayer::Confirmation => {
                let pending = self.chrome.delete_confirm();
                if pending {
                    self.chrome.set_delete_confirm(false);
                }
                pending
            }
            EscapeLayer::QuickRange => self.chrome.quick_range().dismiss(),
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
                    tools.arm(Tool::Pointer);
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
            EscapeLayer::Pointer => {
                let armed = tools.tool() != Tool::Pointer;
                tools.arm(Tool::Pointer);
                armed
            }
            EscapeLayer::HistoryRun => host.cancel_history(),
        });
    }
    fn copy_selected(&mut self, host: &mut DrawingAccess<'_>, effects: &mut DrawingEffects) {
        if let Some(drawing) = host
            .drawings()
            .selected()
            .and_then(|index| host.drawings().items().get(index))
        {
            self.chrome.copy_drawing(drawing);
            effects.note("Drawing copied. Press Ctrl+V to paste.", Instant::now());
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

use crate::drawings;
use quantick_drawings::{DrawingEffect, DrawingIntent};
pub(crate) const DUPLICATE_OFFSET_BARS: f32 = 2.0;
impl DrawingControllerAccess<'_> {
    pub(crate) fn request_delete_selected(
        &mut self,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        now: Instant,
    ) {
        // The toast names what went (their name, else the tool's): an undo is
        // useless to a trader who cannot tell what it would bring back.
        for effect in host.update(DrawingIntent::DeleteSelected { force: false }) {
            match effect {
                DrawingEffect::Deleted { id, label } => {
                    self.chrome.set_delete_confirm(false);
                    // The instance dies with its drawing, not on a closed bar
                    // a quiet tape may never bring.
                    host.remove_strategy(id);
                    effects.note_with_undo(format!("{label} deleted."), now);
                }
                DrawingEffect::ConfirmDelete => self.chrome.set_delete_confirm(true),
                DrawingEffect::HistoryReplaced
                | DrawingEffect::Placed { .. }
                | DrawingEffect::NotPlaced { .. }
                | DrawingEffect::Removed { .. }
                | DrawingEffect::RemovalRefused { .. } => {}
            }
        }
    }
    pub(crate) fn apply_drawing_chrome(
        &mut self,
        ask: crate::surfaces::drawing_chrome::DrawingChromeAsk,
        host: &mut DrawingAccess<'_>,
        alerts: &mut dyn crate::audio::AlertSink,
        now: Instant,
    ) -> DrawingEffects {
        let mut output = DrawingEffects::default();
        let effects = &mut output;
        let mut ask = ask;
        self.apply_pending_placement(&mut ask, host, effects, now);
        self.apply_selection_edit(&mut ask, host, effects, now);
        self.apply_preferences_and_copy(&mut ask, host, effects, alerts, now);
        self.apply_clear(&mut ask, host, effects, now);
        self.apply_manager_rows(&mut ask, host, effects, now);
        self.apply_editor_completion(&mut ask, host, effects);
        output
    }
    fn apply_selection_edit(
        &mut self,
        ask: &mut crate::surfaces::drawing_chrome::DrawingChromeAsk,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        now: Instant,
    ) {
        if let Some(edited) = ask.edited.take() {
            // Through the selection, never `items_mut`: that hatch is
            // documented for derived-state refresh only, and a style or a
            // note's words take part in payload equality — writing them through
            // it would let an unrelated in-flight gesture swallow this edit.
            let drawings = host.drawings_mut();
            if let Some(index) = drawings.selected() {
                if drawings.items()[index].magnet != edited.magnet {
                    effects.own_magnet = Some((edited.id, edited.magnet));
                }
                drawings.replace_edited(index, *edited);
            }
        }
        if let Some(edit) = ask.commit_edit_gesture.take() {
            if let Some(after) = host.drawing_at(edit.tab, edit.side, edit.index) {
                host.presets_of(edit.tab, edit.side)
                    .on(&mut *self.presets)
                    .remember_last_style(&edit.before, after);
            }
            host.record(edit.tab, edit.side, edit.index, edit.before);
        }
        for intent in ask.toggle_selected.intents() {
            host.update(intent);
        }
        if ask.request_delete {
            self.request_delete_selected(host, effects, now);
        }
        if ask.cancel_delete {
            // After the request, never before: a frame carrying both must end
            // with the prompt gone, and a delete on a locked object raises it.
            self.chrome.set_delete_confirm(false);
        }
        if ask.force_delete {
            for effect in host.update(DrawingIntent::DeleteSelected { force: true }) {
                if let DrawingEffect::Deleted { id, .. } = effect {
                    host.remove_strategy(id);
                    effects.note_with_undo("Drawing deleted.", now);
                }
            }
        }
    }
    fn apply_preferences_and_copy(
        &mut self,
        ask: &mut crate::surfaces::drawing_chrome::DrawingChromeAsk,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        alerts: &mut dyn crate::audio::AlertSink,
        now: Instant,
    ) {
        if ask.duplicate {
            self.duplicate_selected_drawing(host, effects, alerts);
        }
        let (tab, side) = host.target();
        let pane = host.presets_of(tab, side);
        if ask.draw_again.is_some()
            && let Some(drawing) = host.drawings_mut().selected_mut()
        {
            pane.on(&mut *self.presets).prepare_repeat(drawing);
        }
        effects.arm = effects.arm.or(ask.draw_again);
        if let Some(saved) = ask.saved_default {
            // Nothing to undo: this changed a preference, not the chart.
            effects.note(saved.message(), now);
        }
        for write in ask.presets.drain(..) {
            write.apply_to(self.presets);
        }
        if ask.sweep_authored {
            let removed = host.remove_authored();
            if removed > 0 {
                effects.note_with_undo(format!("{removed} object(s) placed for you removed."), now);
            }
        }
    }
    fn apply_clear(
        &mut self,
        ask: &mut crate::surfaces::drawing_chrome::DrawingChromeAsk,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        now: Instant,
    ) {
        if ask.delete_all {
            let deleted = host.delete_all_drawings();
            // Every armed instance just lost its drawing at once; sweep them
            // now so no resting bot order outlives its badge.
            if deleted > 0 {
                // Logged, so a toast nobody remembers asking for has a time
                // to line up against the rest of the session.
                tracing::info!(target: "quantick::app", event_code = "DRAWINGS_DELETED_ALL", deleted, "all drawings deleted");
                effects.note_with_undo("All drawings deleted.", now);
            }
        }
    }
    fn apply_manager_rows(
        &mut self,
        ask: &mut crate::surfaces::drawing_chrome::DrawingChromeAsk,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        now: Instant,
    ) {
        if let Some(index) = ask
            .manager_select
            .filter(|index| *index < host.drawings().items().len())
        {
            host.drawings_mut().select(Some(index));
            host.center_on_drawing(index);
        }
        // Through `get`, never `[]`: the rows were snapshotted before any of
        // the four pieces drew, and a destructive ask applied above — delete
        // all, the assistant sweep, a confirmed delete — can have shortened
        // the list under an index that was valid when the row was clicked. The
        // store's own setters are already bounds-safe; these two reads were
        // the only raw ones left.
        if let Some(hidden) = ask
            .manager_toggle_hidden
            .and_then(|index| Some((index, host.drawings().items().get(index)?.hidden)))
        {
            host.drawings_mut().set_hidden_at(hidden.0, !hidden.1);
        }
        if let Some(locked) = ask
            .manager_toggle_locked
            .and_then(|index| Some((index, host.drawings().items().get(index)?.locked)))
        {
            host.drawings_mut().set_locked_at(locked.0, !locked.1);
        }
        if let Some(index) = ask.manager_bring_to_front {
            host.drawings_mut().bring_to_front(index);
        }
        if let Some(index) = ask.manager_delete {
            // The exact same command path as the inspector button and the
            // keyboard: select, then request. Locked rows raise the same
            // confirmation in the inspector.
            host.drawings_mut().select(Some(index));
            self.request_delete_selected(host, effects, now);
        }
    }
    fn apply_editor_completion(
        &mut self,
        ask: &mut crate::surfaces::drawing_chrome::DrawingChromeAsk,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
    ) {
        if ask.show_all {
            host.drawings_mut().set_all_hidden(false);
        }
        if ask.unlock_all {
            host.drawings_mut().set_all_locked(false);
        }
        #[cfg(any(feature = "drawing-harness", test))]
        if ask.place_text_note && self.place_text_note(host) {
            self.chrome.note_text_note_placed();
        }
        if let Some(edit) = ask.record_inline_edit.take() {
            host.record(edit.tab, edit.side, edit.index, edit.before);
        }
        if ask.content_editing_changed {
            host.sync_inline(self.chrome);
        }
        if self.chrome.take_inspector_position_dirty() {
            effects.inspector_moved = true;
        }
    }

    pub(crate) fn duplicate_selected_drawing(
        &mut self,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        alerts: &mut dyn crate::audio::AlertSink,
    ) {
        let side = host.target().1;
        let Some(duplicated) = host
            .drawings_mut()
            .duplicate_selected(DUPLICATE_OFFSET_BARS)
        else {
            return;
        };
        self.carry_strategy_to_duplicate(host, effects, alerts, side, duplicated);
    }
    fn carry_strategy_to_duplicate(
        &mut self,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        alerts: &mut dyn crate::audio::AlertSink,
        side: crate::pane::PaneSide,
        duplicated: drawings::Duplicated,
    ) {
        for (spec, label) in host.watching_strategies(duplicated.source) {
            if let Err(reason) = host.arm_copy(side, duplicated.copy, &spec, label, alerts) {
                effects.note(
                    format!("the copy carries no strategy: {reason}"),
                    Instant::now(),
                );
                // The refusal is the copy's, not one bot's: say it once.
                break;
            }
        }
    }
}

pub(crate) struct RegisteredDrawingAction {
    /// The quick-range button's control id, for the refusal log.
    pub(crate) action_id: &'static str,
    pub(crate) capability: &'static str,
    pub(crate) version: u32,
    pub(crate) input: serde_json::Value,
    pub(crate) pending: PendingDrawingAction,
}

#[must_use]
pub(crate) struct PendingDrawingAction(
    quantick_chart_interaction::quick_range::conversion_plan::PendingConversion,
);
impl DrawingControllerAccess<'_> {
    pub(crate) fn begin_registered_action(
        &mut self,
        ask: &mut crate::surfaces::drawing_chrome::DrawingChromeAsk,
    ) -> Option<RegisteredDrawingAction> {
        use crate::surfaces::drawing_chrome::QuickRangeActionUi as _;
        if ask.dismiss_quick_range {
            self.chrome.quick_range().dismiss();
        }
        let request = ask
            .place_quick_range
            .take_if(|placement| !placement.conversion.request().action.arms_placement())?;
        let operation = request.conversion.request();
        let Some(input) = quantick_control_handlers::annotate::quick_range_input(
            operation,
            crate::control::annotated_side(request.side),
        ) else {
            self.chrome.quick_range().finish_conversion(
                request.conversion,
                quantick_chart_interaction::quick_range::conversion_plan::PlacementOutcome::InputInvalid,
            );
            tracing::warn!(target:"quantick::control",event_code="QUICK_RANGE_INPUT_INVALID","the quick-range drawing coordinates could not be serialized");
            return None;
        };
        Some(RegisteredDrawingAction {
            action_id: operation.action.control_id(),
            capability: operation.action.capability_id(),
            version: operation.action.capability_version(),
            input,
            pending: PendingDrawingAction(request.conversion),
        })
    }
    /// A conversion the trader finishes by hand: the range's leg becomes the
    /// draft's first anchors and the tool is armed so the next click places
    /// the rest through the tool's own placement.
    fn apply_pending_placement(
        &mut self,
        ask: &mut crate::surfaces::drawing_chrome::DrawingChromeAsk,
        host: &mut DrawingAccess<'_>,
        effects: &mut DrawingEffects,
        now: Instant,
    ) {
        use crate::{drawings, surfaces::drawing_chrome::QuickRangeActionUi as _};
        use quantick_chart_interaction::quick_range::conversion_plan::PlacementOutcome;
        let Some(request) = ask
            .place_quick_range
            .take_if(|placement| placement.conversion.request().action.arms_placement())
        else {
            return;
        };
        let operation = request.conversion.request().clone();
        let (tab, side) = (operation.context.owner.tab, request.side);
        let points = operation
            .anchors
            .map(|anchor| drawings::ChartPoint::at_time(anchor.bar, anchor.price, anchor.time_ms));
        let presets = host.presets_of(tab, side).on(&*self.presets);
        let seeded = drawings::DrawingTool::by_id(operation.action.tool_id()).filter(|tool| {
            let opening = presets.new_drawing(*tool);
            host.seed_draft(tab, side, *tool, &operation.band, &points, opening)
        });
        let outcome = PlacementOutcome::of(seeded.is_some());
        let readback = self
            .chrome
            .quick_range()
            .finish_conversion(request.conversion, outcome);
        effects.arm = seeded.or(effects.arm);
        if readback.explain_refusal {
            effects.note(super::QUICK_RANGE_REFUSED, now);
        }
    }
    pub(crate) fn finish_registered_action(
        &mut self,
        pending: PendingDrawingAction,
        outcome: quantick_chart_interaction::quick_range::conversion_plan::PlacementOutcome,
    ) -> bool {
        self.chrome
            .quick_range()
            .finish_conversion(pending.0, outcome)
            .explain_refusal
    }
}
