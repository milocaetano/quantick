//! Executes one frame's [`DrawingChromeAsk`] against the drawing pane.
//!
//! Contract: the host lends the chrome [`State`], the preset bank and a
//! [`DrawingDesk`] over its panes, and gets a [`DrawingOutcome`] back. The
//! arms run in one fixed order (selection edit, preferences and copy, clear,
//! manager rows, editor completion), because one frame can carry asks from
//! all four chrome pieces and a later arm reads what an earlier one left. The
//! host keeps the clock, the toast, the rail and the inline editor's pane
//! sync: notices come back unstamped, the picked tool and the sync as facts.
//! A quick-range conversion and the harness's text note stay the host's.
use crate::error::ModelError;
use super::{DrawingChromeAsk, Intent, Model, State};
use crate::Model as _;
use quantick_alerts::delivery::AlertSink;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::presets::PresetStore;
use quantick_drawings::{
    ChartPoint, DrawingBand, DrawingEffect, DrawingId, DrawingIntent, DrawingTool, Duplicated,
    NewDrawing, PresetContext,
};
use quantick_strategy::presets::StoredPreset;

#[cfg(test)]
#[path = "execute_tests.rs"]
mod tests;

/// How far a duplicate or a paste lands from its source, so the copy is
/// visibly a copy.
pub const DUPLICATE_OFFSET_BARS: f32 = 2.0;

use crate::toast::Panes;
pub type Drawings = quantick_drawings::Drawings<DrawingTool>;

/// The drawing pane's primitives the executor needs, and no more.
///
/// The target pane is the one the drawing chrome edits (the host's drawing
/// pane on the active tab); `tab` and `side` name a pane by the tab's stable
/// id, because an edit recorded before a tab switch must land where it began.
pub trait DrawingDesk {
    /// The target pane's marks.
    fn drawings(&self) -> &Drawings;
    /// The target pane's marks, ready for an edit at the pane's current zoom.
    fn drawings_mut(&mut self) -> &mut Drawings;
    /// The target pane, as (stable tab id, side).
    fn target(&self) -> (u64, PaneSide);
    /// Fold one intent into the target pane's marks, letting go of whatever
    /// rode a mark that went.
    fn update(&mut self, intent: DrawingIntent) -> Vec<DrawingEffect>;
    /// Disarm the strategy instance riding drawing `id` on the target pane.
    fn remove_strategy(&mut self, id: DrawingId);
    /// The saved-defaults context of a pane; a tab that is gone answers the
    /// default canvas's.
    fn presets_of(&self, tab: u64, side: PaneSide) -> PresetContext<()>;
    fn drawing_at(&self, tab: u64, side: PaneSide, index: usize) -> Option<&super::Drawing>;
    /// Record `before` as one undo entry for that pane's object `index`.
    fn record(&mut self, tab: u64, side: PaneSide, index: usize, before: super::Drawing);
    /// Take every assistant-placed object off every pane; answers how many
    /// went and which panes (tab id, side) lost some.
    fn remove_authored(&mut self) -> (usize, Panes);
    /// Delete every object on the target pane; answers how many.
    fn delete_all_drawings(&mut self) -> usize;
    fn center_on_drawing(&mut self, index: usize);
    /// Seed a draft on one pane; refused when its tab is gone or its drawing
    /// scope is not ready.
    fn seed_draft(
        &mut self,
        tab: u64,
        side: PaneSide,
        tool: DrawingTool,
        band: &DrawingBand,
        points: &[ChartPoint],
        opening: NewDrawing,
    ) -> bool;
    /// The strategies armed on `source`, each with its label.
    fn watching_strategies(&self, source: DrawingId) -> Vec<(StoredPreset, String)>;
    /// Arm `spec` on the drawing `copy`; `Err` says why the copy carries none.
    fn arm_copy(
        &mut self,
        side: PaneSide,
        copy: DrawingId,
        spec: &StoredPreset,
        label: String,
        alerts: &mut dyn AlertSink,
    ) -> Result<(), ModelError>;
}

/// A line owed to the trader, in the order it was earned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    /// The line offers Undo: it reports a change to the chart, made on these
    /// panes; empty when it offers none.
    pub undo: Panes,
}

/// What the host still has to do after [`execute`].
#[derive(Debug, Default, PartialEq)]
pub struct DrawingOutcome {
    pub notices: Vec<Notice>,
    /// Pick this tool as the rail does: the bar's pencil was clicked.
    pub arm: Option<DrawingTool>,
    /// The selection's own magnet, when the applied edit moved it.
    pub own_magnet: Option<(DrawingId, bool)>,
    /// Every pane must hear where the inline editor's caret now is.
    pub sync_inline: bool,
    /// The parked inspector position owes the workspace file a write.
    pub inspector_moved: bool,
}

impl DrawingOutcome {
    fn note(&mut self, text: impl Into<String>) {
        self.push(text.into(), Vec::new());
    }
    fn note_with_undo(&mut self, text: impl Into<String>, panes: Panes) {
        self.push(text.into(), panes);
    }
    fn push(&mut self, text: String, undo: Panes) {
        self.notices.push(Notice { text, undo });
    }
}

/// Apply `ask` in the order the module contract names.
pub fn execute(
    mut ask: DrawingChromeAsk,
    state: &mut State,
    presets: &mut PresetStore,
    desk: &mut impl DrawingDesk,
    alerts: &mut dyn AlertSink,
) -> DrawingOutcome {
    let mut out = DrawingOutcome::default();
    selection_edit(&mut ask, state, presets, desk, &mut out);
    preferences_and_copy(&mut ask, presets, desk, alerts, &mut out);
    if ask.delete_all {
        let panes = vec![desk.target()];
        let deleted = desk.delete_all_drawings();
        if deleted > 0 {
            // Logged, so a toast nobody remembers asking for has a time
            // to line up against the rest of the session.
            tracing::info!(target: "quantick::app", event_code = "DRAWINGS_DELETED_ALL", deleted, "all drawings deleted");
            out.note_with_undo("All drawings deleted.", panes);
        }
    }
    manager_rows(&ask, state, desk, &mut out);
    editor_completion(&mut ask, state, desk, &mut out);
    out
}

/// Delete the selection through the confirmation rule: a locked object
/// raises the question instead of going.
pub fn request_delete(state: &mut State, desk: &mut impl DrawingDesk) -> DrawingOutcome {
    let mut out = DrawingOutcome::default();
    delete_into(state, desk, &mut out);
    out
}

/// Copy the selection [`DUPLICATE_OFFSET_BARS`] along, carrying every
/// strategy that watched the source onto the copy.
pub fn duplicate(desk: &mut impl DrawingDesk, alerts: &mut dyn AlertSink) -> DrawingOutcome {
    let mut out = DrawingOutcome::default();
    duplicate_into(desk, alerts, &mut out);
    out
}

fn delete_into(state: &mut State, desk: &mut impl DrawingDesk, out: &mut DrawingOutcome) {
    // The notice names what went (their name, else the tool's): an undo is
    // useless to a trader who cannot tell what it would bring back.
    let panes = vec![desk.target()];
    for effect in desk.update(DrawingIntent::DeleteSelected { force: false }) {
        match effect {
            DrawingEffect::Deleted { id, label } => {
                confirm_delete(state, false);
                // The instance dies with its drawing, not on a closed bar
                // a quiet tape may never bring.
                desk.remove_strategy(id);
                out.note_with_undo(format!("{label} deleted."), panes.clone());
            }
            DrawingEffect::ConfirmDelete => confirm_delete(state, true),
            DrawingEffect::HistoryReplaced
            | DrawingEffect::Placed { .. }
            | DrawingEffect::NotPlaced { .. }
            | DrawingEffect::Removed { .. }
            | DrawingEffect::RemovalRefused { .. } => {}
        }
    }
}

fn duplicate_into(
    desk: &mut impl DrawingDesk,
    alerts: &mut dyn AlertSink,
    out: &mut DrawingOutcome,
) {
    let side = desk.target().1;
    let Some(Duplicated { source, copy }) = desk
        .drawings_mut()
        .duplicate_selected(DUPLICATE_OFFSET_BARS)
    else {
        return;
    };
    for (spec, label) in desk.watching_strategies(source) {
        if let Err(reason) = desk.arm_copy(side, copy, &spec, label, alerts) {
            out.note(format!("the copy carries no strategy: {reason}"));
            // The refusal is the copy's, not one bot's: say it once.
            break;
        }
    }
}

fn confirm_delete(state: &mut State, asking: bool) {
    Model::update(state, Intent::ConfirmDelete(asking));
}

fn selection_edit(
    ask: &mut DrawingChromeAsk,
    state: &mut State,
    presets: &mut PresetStore,
    desk: &mut impl DrawingDesk,
    out: &mut DrawingOutcome,
) {
    if let Some(edited) = ask.edited.take() {
        // Through the selection, never `items_mut`: that hatch is
        // documented for derived-state refresh only, and a style or a
        // note's words take part in payload equality — writing them through
        // it would let an unrelated in-flight gesture swallow this edit.
        let drawings = desk.drawings_mut();
        if let Some(index) = drawings.selected() {
            if drawings.items()[index].magnet != edited.magnet {
                out.own_magnet = Some((edited.id, edited.magnet));
            }
            drawings.replace_edited(index, *edited);
        }
    }
    if let Some(edit) = ask.commit_edit_gesture.take() {
        if let Some(after) = desk.drawing_at(edit.tab, edit.side, edit.index) {
            desk.presets_of(edit.tab, edit.side)
                .on(&mut *presets)
                .remember_last_style(&edit.before, after);
        }
        desk.record(edit.tab, edit.side, edit.index, edit.before);
    }
    for intent in ask.toggle_selected.intents() {
        desk.update(intent);
    }
    if ask.request_delete {
        delete_into(state, desk, out);
    }
    if ask.cancel_delete {
        // After the request, never before: a frame carrying both must end
        // with the prompt gone, and a delete on a locked object raises it.
        confirm_delete(state, false);
    }
    if ask.force_delete {
        let panes = vec![desk.target()];
        for effect in desk.update(DrawingIntent::DeleteSelected { force: true }) {
            if let DrawingEffect::Deleted { id, .. } = effect {
                desk.remove_strategy(id);
                out.note_with_undo("Drawing deleted.", panes.clone());
            }
        }
    }
}

fn preferences_and_copy(
    ask: &mut DrawingChromeAsk,
    presets: &mut PresetStore,
    desk: &mut impl DrawingDesk,
    alerts: &mut dyn AlertSink,
    out: &mut DrawingOutcome,
) {
    if ask.duplicate {
        duplicate_into(desk, alerts, out);
    }
    let (tab, side) = desk.target();
    let pane = desk.presets_of(tab, side);
    if ask.draw_again.is_some()
        && let Some(drawing) = desk.drawings_mut().selected_mut()
    {
        pane.on(&mut *presets).prepare_repeat(drawing);
    }
    out.arm = ask.draw_again;
    if let Some(saved) = ask.saved_default {
        // Nothing to undo: this changed a preference, not the chart.
        out.note(saved.message());
    }
    for write in ask.presets.drain(..) {
        write.apply_to(presets);
    }
    if ask.sweep_authored {
        let (removed, panes) = desk.remove_authored();
        if removed > 0 {
            out.note_with_undo(format!("{removed} object(s) placed for you removed."), panes);
        }
    }
}

fn manager_rows(
    ask: &DrawingChromeAsk,
    state: &mut State,
    desk: &mut impl DrawingDesk,
    out: &mut DrawingOutcome,
) {
    if let Some(index) = ask
        .manager_select
        .filter(|index| *index < desk.drawings().items().len())
    {
        desk.drawings_mut().select(Some(index));
        desk.center_on_drawing(index);
    }
    // By id: a destructive ask applied above (delete all, the assistant
    // sweep, a confirmed delete) can have moved the rows since the click. A
    // gone object or a lent mark's lock is refused, as MCP's call is.
    if let Some((id, edit)) = &ask.object_edit {
        let _ = edit.apply(desk.drawings_mut(), *id);
    }
    if let Some(index) = ask.manager_delete {
        // The exact same command path as the inspector button and the
        // keyboard: select, then request. Locked rows raise the same
        // confirmation in the inspector.
        desk.drawings_mut().select(Some(index));
        delete_into(state, desk, out);
    }
}

fn editor_completion(
    ask: &mut DrawingChromeAsk,
    state: &mut State,
    desk: &mut impl DrawingDesk,
    out: &mut DrawingOutcome,
) {
    if ask.show_all {
        desk.drawings_mut().set_all_hidden(false);
    }
    if ask.unlock_all {
        desk.drawings_mut().set_all_locked(false);
    }
    if let Some(edit) = ask.record_inline_edit.take() {
        desk.record(edit.tab, edit.side, edit.index, edit.before);
    }
    out.sync_inline = ask.content_editing_changed;
    out.inspector_moved = Model::update(state, Intent::TakePositionDirty).inspector_position_dirty;
}
