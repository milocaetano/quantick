//! Indicators kept consistent with the layout their pane shows: one
//! indicator put on one pane, a layout's saved set materialised, and an add,
//! a removal, a hide, an input edit, a style edit or a mouse guide mirrored
//! onto every pane showing the same layout.
//!
//! Contract: the host implements [`IndicatorPanes`] once over the panes it
//! holds and lends it, with the indicator registry, the layout store and the
//! script library, as an [`IndicatorLayout`]; which pane gets what, and in
//! what order the registry, the layout entry and the views change, is
//! decided here over `quantick_workspace::indicator_mirror`'s plans. The host
//! owns the panes, their workers and the clock; it tells the time (`now`),
//! which stamps the layout store's change.
//!
//! **Indicators: the layout is edited, then mirrored to its panes.** An edit
//! on one pane — add, remove, hide, retune, restyle — is written into that
//! pane's layout entry *from the edit itself* (the kind added, the index
//! removed, the values the trader committed) and then applied to every other
//! pane showing the same layout, in every tab, by *layout index*: the n-th
//! indicator of a pane is the n-th of every pane on that layout. Nothing here
//! reads a view back to learn what the layout holds: a view is the worker's
//! answer, which lands later and may be a preview the trader will discard.
//!
//! Operator-attached scripts (the annotate tier) stay on the pane they were
//! attached to and out of every layout: they are an agent's overlay, removed
//! by the agent, and were never part of what a trader keeps.

use crate::input_orders::InputOrders;
use quantick_chart::indicator_registry::{IndicatorHost, IndicatorRegistry, TabSlot};
use quantick_chart::indicator_session::{IndicatorCommand, IndicatorSource, SlotId};
use quantick_chart::indicator_style::{PlotOverride, StyleOverride};
use quantick_chart::indicator_views::{IndicatorView, IndicatorViews};
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::native_indicator as wire;
use quantick_engine::invariant::Invariant as _;
use quantick_indicators::script_runtime::is_javascript;
use quantick_indicators::{InputSpec, InputValue, carry_by_name};
use quantick_stores::indicator_state::{SavedInputExt as _, SavedPlotStyleExt as _};
use quantick_stores::script_library::{LoadedScript, ScriptLibrary, script_title};
use quantick_workspace::indicator_document::SavedPlotStyle;
use quantick_workspace::indicator_document::{SavedIndicator, SavedInput, SavedKind};
use quantick_workspace::indicator_mirror::{self as mirror, LayoutEdit, MirrorAction, SavedInputs};
use quantick_workspace::layout_document::LayoutId;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::WorkspaceId;
use std::time::Instant;

#[cfg(test)]
#[path = "indicator_layout_tests.rs"]
mod indicator_layout_tests;

pub use quantick_drawings::desk::PaneAt;

/// What the layout sync reads off one pane.
pub struct PaneRead<'a> {
    /// The pane's stable id.
    pub id: u64,
    /// The strip layout the pane shows now.
    pub shows: Option<LayoutId>,
    /// The layout the pane names, an opening request included; resolved
    /// against the session for the pane's own layout.
    pub named: Option<LayoutId>,
    pub views: &'a IndicatorViews,
}

/// The panes of the bound workspace, as the indicator layout sync reads them.
pub trait PaneReads {
    /// The workspace these panes belong to.
    fn workspace(&self) -> WorkspaceId;
    /// Every pane there is, tab by tab.
    fn addresses(&self) -> Vec<PaneAt>;
    fn pane(&self, at: PaneAt) -> Option<PaneRead<'_>>;
}

/// The panes of the bound workspace, as the indicator layout sync writes
/// them. The host owns the panes, their workers and their threads.
pub trait IndicatorPanes: PaneReads {
    /// One pane as the registry's attach and remove reach it.
    type Pane: IndicatorHost;
    fn host(&mut self, at: PaneAt) -> Option<&mut Self::Pane>;
    fn views_mut(&mut self, at: PaneAt) -> Option<&mut IndicatorViews>;
    /// Send the pane's indicator worker one command.
    fn send(&mut self, at: PaneAt, command: IndicatorCommand);
}

/// Layout persistence owed by an already applied indicator edit.
pub enum IndicatorEdit {
    Attached(quantick_chart::indicator_registry::IndicatorAttachment),
    Hidden(TabSlot),
    Remove(TabSlot),
    Inputs(TabSlot, Vec<InputValue>),
    Style(TabSlot),
}

impl IndicatorEdit {
    #[must_use]
    pub fn target(&self) -> TabSlot {
        match self {
            Self::Attached(attachment) => attachment.target,
            Self::Hidden(target)
            | Self::Remove(target)
            | Self::Inputs(target, _)
            | Self::Style(target) => *target,
        }
    }
}

/// The panes lent with the state their indicators are kept in.
pub struct IndicatorLayout<'a, P> {
    pub panes: P,
    pub registry: &'a mut IndicatorRegistry,
    pub store: &'a mut LayoutStore,
    pub library: &'a ScriptLibrary,
    /// What order each script's saved input values are in.
    pub orders: &'a mut InputOrders,
    /// When this edit happens: it starts the layout store's save clock.
    pub now: Instant,
}

/// One mirrored action, addressed by tab id and side.
type Mirrored = MirrorAction<PaneAt, SlotId>;

impl<P: IndicatorPanes> IndicatorLayout<'_, P> {
    fn mark_dirty(&mut self) {
        self.store.mark_changed(self.now);
    }

    /// `slot` on the pane at `at`, addressed in full.
    pub fn slot_at(&self, (tab, side): PaneAt, slot: SlotId) -> Option<TabSlot> {
        Some(TabSlot {
            workspace: self.panes.workspace(),
            pane: self.panes.pane((tab, side))?.id,
            tab,
            side,
            slot,
        })
    }

    /// The tab and place of the pane with stable id `pane` in tab `tab`.
    pub fn locate(&self, tab: u64, pane: u64) -> Option<PaneAt> {
        let mut addresses = self.panes.addresses().into_iter();
        addresses.find(|&at| at.0 == tab && self.panes.pane(at).is_some_and(|read| read.id == pane))
    }

    /// Apply an owner-validated edit: mirror it, then start the save clock.
    pub fn apply(&mut self, edit: IndicatorEdit) {
        match edit {
            IndicatorEdit::Attached(attached) => {
                if let Some(kind) = attached.layout_entry {
                    self.mirror_add(attached.target, &kind);
                }
            }
            IndicatorEdit::Hidden(target) => self.mirror_hidden(target),
            IndicatorEdit::Remove(target) => {
                // Read its layout position before either mirror or origin cleanup.
                self.mirror_remove(target);
                let at = (target.tab, target.side);
                if self.panes.pane(at).is_none() {
                    return;
                }
                self.registry.remove(self.panes.host(at), target);
            }
            IndicatorEdit::Inputs(target, values) => self.mirror_inputs(target, &values),
            IndicatorEdit::Style(target) => self.mirror_style(target),
        }
        self.mark_dirty();
    }

    /// Add one indicator to one pane, with no fan-out and no dirty mark —
    /// the primitive both the mirror and the materialisation are built on.
    pub fn add(&mut self, at: PaneAt, kind: &SavedKind) -> Option<SlotId> {
        let name = match kind {
            // Unresolved on purpose: the worker owns the catalog, and an id
            // it does not know becomes an error slot naming it.
            SavedKind::Native { id } => {
                let source = IndicatorSource::Native {
                    id: id.clone(),
                    values: Vec::new(),
                };
                let slot = self.panes.host(at)?.add(source);
                let owner = self.slot_at(at, slot).invariant("existing indicator pane");
                self.registry.register_restored(owner, kind.clone());
                return Some(slot);
            }
            SavedKind::Script { name } => name,
        };
        // A script the library lacks or cannot read still takes a slot, an
        // error slot saying so: the layout addresses its panes by entry
        // index, so a missing slot would land every later edit one entry off.
        let library = self.library;
        let loaded = library.load(name);
        let index = loaded.index();
        // A retired built-in's name loads, and is saved again as, its twin.
        let renamed;
        let (name, kind) = match index.map(|index| &library.entries()[index].name) {
            Some(resolved) if resolved != name => {
                renamed = SavedKind::Script {
                    name: resolved.clone(),
                };
                (resolved, &renamed)
            }
            _ => (name, kind),
        };
        self.orders.forget_unless_running(self.registry, name);
        let file_info = index.and_then(|index| self.library.file_info(index));
        let added = match loaded {
            LoadedScript::Read { text, .. } => {
                let source = IndicatorSource::Script {
                    name: name.clone(),
                    text,
                };
                Ok(self.panes.host(at)?.add(source))
            }
            LoadedScript::Unreadable { message, .. } => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "INDICATOR_SCRIPT_UNREADABLE",
                    script = %name,
                    error = %message,
                    action = "error_slot_shown",
                    "cannot read an indicator script"
                );
                // The worker draws the last version that worked, if any.
                if index.is_some_and(|index| library.last_good(index).is_some()) {
                    let name = name.clone();
                    let source = IndicatorSource::Unread {
                        legible: index.map_or_else(String::new, |at| library.legible(at)),
                        name,
                        message,
                    };
                    Ok(self.panes.host(at)?.add(source))
                } else {
                    Err(message)
                }
            }
            LoadedScript::Missing { message } => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "INDICATOR_STATE_SCRIPT_MISSING",
                    script = %name,
                    action = "error_slot_shown",
                    "the layout references a script the library no longer has"
                );
                Err(message)
            }
        };
        let slot = match added {
            Ok(slot) => slot,
            Err(message) => {
                let views = self.panes.views_mut(at)?;
                views.show_unloaded_script(name, script_title(name), message)
            }
        };
        let owner = self.slot_at(at, slot).invariant("existing indicator pane");
        self.registry.register_restored(owner, kind.clone());
        if let (Some(index), Some((_, mtime))) = (index, file_info) {
            self.registry.watch_script(owner, index, mtime);
        }
        Some(slot)
    }

    /// Lend `slot` the last version of its script that worked, for its worker
    /// to draw if the file does not. Sent after the slot's saved inputs, which
    /// the file may work or fail with.
    fn stand_by(&mut self, at: PaneAt, slot: SlotId, kind: &SavedKind) {
        let SavedKind::Script { name } = kind else {
            return;
        };
        let index = self.library.index_of(name);
        if let Some(text) = index.and_then(|index| self.library.last_good(index)) {
            let name = name.clone();
            let good = IndicatorSource::Script { name, text };
            let command = IndicatorCommand::StandBy { slot, good };
            self.panes.send(at, command);
        }
    }

    /// Take every layout slot off one pane, view and worker alike.
    pub fn remove_layout_indicators(&mut self, at: PaneAt) {
        for slot in self.registry.layout_slots_at(at.0, at.1) {
            let target = self.slot_at(at, slot).invariant("existing indicator pane");
            self.remove_silently(target);
        }
    }

    /// Remove one slot with no fan-out and no dirty mark.
    fn remove_silently(&mut self, target: TabSlot) {
        self.registry
            .remove(self.panes.host((target.tab, target.side)), target);
    }

    /// Put a whole saved set on one pane, as [`mirror::materialise`] plans it.
    pub fn materialise(&mut self, at: PaneAt, set: &[SavedIndicator]) {
        for entry in mirror::materialise(set, SavedInput::to_value) {
            let Some(slot) = self.add(at, entry.kind) else {
                continue;
            };
            let owner = self.slot_at(at, slot).invariant("existing indicator pane");
            match entry.inputs {
                SavedInputs::Bind(values) => {
                    let command = IndicatorCommand::SetInputs {
                        slot,
                        values,
                        declared: Vec::new(),
                    };
                    self.panes.send(at, command);
                }
                SavedInputs::Dropped { saved, readable } => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "INDICATOR_STATE_INPUTS_DROPPED",
                    kind = ?entry.kind,
                    saved,
                    readable,
                    action = "declared_defaults_used",
                    "saved indicator inputs could not be read; using the declared defaults"
                ),
                SavedInputs::Defaults => {}
            }
            self.stand_by(at, slot, entry.kind);
            if entry.hidden {
                self.registry.defer_hidden(owner);
            }
            if entry.mouse_vertical_line {
                self.registry.defer_mouse_vertical_line(owner);
            }
            if let Some(styles) = entry.plot_styles {
                let plots = styles.iter().copied().map(SavedPlotStyle::to_override);
                (self.registry).defer_style(owner, StyleOverride::from_plots(plots.collect()));
            }
        }
    }

    fn own_layout(&self, at: PaneAt) -> LayoutId {
        own_layout(&self.panes, self.store, at)
    }

    /// A recipe's set replaces what the pane shows, and its own entries with it.
    /// Drawings stay: they are the market's.
    pub fn show(&mut self, at: PaneAt, set: &[SavedIndicator]) {
        self.remove_layout_indicators(at);
        let layout = self.own_layout(at);
        if let Some(entries) = self.store.session_mut().indicators_mut(layout) {
            *entries = set.to_vec();
        }
        self.materialise(at, set);
        self.mark_dirty();
    }

    /// Take every indicator off every pane, then empty the registry.
    ///
    /// Off each pane's own views rather than the registry's slots: those are
    /// bookkeeping for the state file, and an indicator can be on a pane
    /// without being in it — the autostart hooks add without registering, and
    /// excluding one from the layout drops its entry while it stays on screen.
    /// Walking the registry would leave those behind for the next set to
    /// stack on top of.
    pub fn clear_all(&mut self) {
        for at in self.panes.addresses() {
            let Some(pane) = self.panes.pane(at) else {
                continue;
            };
            let slots: Vec<SlotId> = pane.views.all().iter().map(|view| view.slot).collect();
            if let Some(host) = self.panes.host(at) {
                slots.into_iter().for_each(|slot| host.remove(slot));
            }
        }
        self.registry.clear();
        self.mark_dirty();
    }

    fn edit_coordinates(&self, origin: TabSlot) -> Option<(LayoutId, usize)> {
        edit_coordinates(&self.panes, self.registry, self.store, origin)
    }

    /// Record `edit` in the origin's layout entry and return what every other
    /// pane on that layout must do; `None` for a slot the layout does not carry.
    fn mirror(&mut self, origin: TabSlot, edit: LayoutEdit) -> Option<Vec<Mirrored>> {
        let at = self.edit_coordinates(origin)?;
        let panes = self.panes.addresses().into_iter().filter_map(|pane| {
            Some(mirror::PaneSlots {
                pane,
                layout: self.panes.pane(pane)?.shows,
                slots: self.registry.layout_slots_at(pane.0, pane.1),
            })
        });
        let panes = panes.collect();
        let entries = self.store.session_mut().indicators_mut(at.0);
        let origin = (origin.tab, origin.side);
        Some(mirror::mirror(entries, at, &origin, edit, panes))
    }

    /// [`Self::mirror`] for an edit of an existing slot: the slots it reaches.
    fn mirror_slots(&mut self, origin: TabSlot, edit: LayoutEdit) -> Option<Vec<TabSlot>> {
        let actions = self.mirror(origin, edit)?;
        let slots = actions.into_iter().filter_map(|action| match action {
            MirrorAction::Edit { pane, slot } => self.slot_at(pane, slot),
            MirrorAction::Add { .. } => None,
        });
        Some(slots.collect())
    }

    /// The origin's own view, for the edit a mirror copies.
    pub(crate) fn view_at(&self, at: TabSlot) -> Option<&IndicatorView> {
        view_at(&self.panes, at)
    }

    fn view_mut(&mut self, at: TabSlot) -> Option<&mut IndicatorView> {
        self.panes.views_mut((at.tab, at.side))?.view_mut(at.slot)
    }

    /// Mirror an add: the layout gains the entry, and the same kind goes on
    /// every other pane showing it, so the new indicator is on every such
    /// chart the frame it was asked for.
    /// The caller marks save intent once after completing the origin edit.
    fn mirror_add(&mut self, origin: TabSlot, kind: &SavedKind) {
        let actions = self.mirror(origin, LayoutEdit::Add(kind.clone()));
        for action in actions.unwrap_or_default() {
            if let MirrorAction::Add { pane, kind } = action
                && let Some(slot) = self.add(pane, &kind)
            {
                self.stand_by(pane, slot, &kind);
            }
        }
        self.stand_by((origin.tab, origin.side), origin.slot, kind);
    }

    /// Mirror a removal by layout index: the entry goes, and the slot at that
    /// position on every other pane of the layout with it.
    fn mirror_remove(&mut self, origin: TabSlot) {
        let targets = self.mirror_slots(origin, LayoutEdit::Remove);
        for target in targets.unwrap_or_default() {
            self.remove_silently(target);
        }
    }

    /// Mirror an eye toggle: the entry records it, and the same position on
    /// every other pane of the layout follows — now, or once its view is born.
    fn mirror_hidden(&mut self, origin: TabSlot) {
        let Some(hidden) = self.view_at(origin).map(|view| view.hidden) else {
            return;
        };
        let Some(targets) = self.mirror_slots(origin, LayoutEdit::Hidden(hidden)) else {
            return;
        };
        for target in targets {
            let Some(views) = self.panes.views_mut((target.tab, target.side)) else {
                continue;
            };
            let view = views.all().iter().find(|v| v.slot == target.slot);
            match view.map(|view| view.hidden) {
                Some(live) if live != hidden => views.toggle_hidden(target.slot),
                Some(_) => {}
                // Unborn: the queue says what its first frame should be. An
                // unhide takes a queued hide back out, or the view would be
                // born and hidden a moment later.
                None => self.registry.set_deferred_hidden(target, hidden),
            }
        }
        self.mark_dirty();
    }

    /// Mirror committed inputs: the entry records the values the trader
    /// applied, and the same position on every other pane of the layout is
    /// sent them, each value under its input's name: a pane may run another
    /// version of the script than the origin.
    ///
    /// Committed, never previewed: the settings dialog's live preview goes
    /// to the origin's worker alone and never reaches here, so a slider
    /// mid-drag can never land in the file or on another chart.
    fn mirror_inputs(&mut self, origin: TabSlot, values: &[InputValue]) {
        let view = self.view_at(origin);
        let declared = view.map_or_else(Vec::new, |view| view.descriptor.inputs.clone());
        let in_order = self.in_saved_order(origin, &declared, values);
        let saved = in_order.iter().map(SavedInput::from_value).collect();
        let Some(targets) = self.mirror_slots(origin, LayoutEdit::Inputs(saved)) else {
            return;
        };
        for target in targets {
            let at = (target.tab, target.side);
            if self.panes.pane(at).is_some() {
                let command = IndicatorCommand::SetInputs {
                    slot: target.slot,
                    values: values.to_vec(),
                    declared: declared.clone(),
                };
                self.panes.send(at, command);
            }
        }
        self.mark_dirty();
    }

    /// `values`, edited on `origin` under the inputs `declared`, as its entry
    /// saves them: a JavaScript script's by input name, in the order its
    /// saved values are in, an input `declared` lacks keeping what it had.
    fn in_saved_order(
        &self,
        origin: TabSlot,
        declared: &[InputSpec],
        values: &[InputValue],
    ) -> Vec<InputValue> {
        let ordered = saved_order_of(&self.panes, self.registry, self.orders, origin);
        let entry = saved_entry(&self.panes, self.registry, self.store, origin);
        match (ordered, entry) {
            (Some(ordered), Some(entry)) if !declared.is_empty() => {
                let current: Vec<_> = entry.inputs.iter().map(SavedInput::to_value).collect();
                carry_by_name(declared, values, &ordered, &current)
            }
            _ => values.to_vec(),
        }
    }

    /// The inputs script `name`'s saved values are ordered by; see
    /// [`saved_order`].
    pub(crate) fn saved_order(&self, name: &str) -> Option<Vec<InputSpec>> {
        saved_order(&self.panes, self.registry, self.orders, name)
    }

    /// Mirror the origin's style layer: the entry records it, and the same
    /// position on every other pane of the layout wears it.
    fn mirror_style(&mut self, origin: TabSlot) {
        let Some(style) = self.view_at(origin).map(|view| view.style.clone()) else {
            return;
        };
        let plots = style.plots().iter().copied();
        let saved = plots.map(SavedPlotStyle::from_override).collect();
        let Some(targets) = self.mirror_slots(origin, LayoutEdit::Styles(saved)) else {
            return;
        };
        for target in targets {
            match self.view_mut(target) {
                Some(view) => view.style = style.clone(),
                None => self.registry.replace_deferred_style(target, style.clone()),
            }
        }
        self.mark_dirty();
    }

    /// Set the per-indicator mouse guide on `slot` of pane `pane` in tab
    /// `tab`, and on every pane of its layout. The origin refuses first: an
    /// unknown pane, a slot off the layout, a closed view or an overlay
    /// writes nothing and answers `false`.
    pub fn set_guide(&mut self, (tab, pane): (u64, u64), slot: SlotId, enabled: bool) -> bool {
        let Some(at) = self.locate(tab, pane) else {
            return false;
        };
        let origin = self.slot_at(at, slot).invariant("addressed indicator pane");
        if self.edit_coordinates(origin).is_none() || !self.set_guide_view(origin, enabled) {
            return false;
        }
        let edit = LayoutEdit::MouseVerticalLine(enabled);
        for target in self.mirror_slots(origin, edit).unwrap_or_default() {
            self.set_guide_view(target, enabled);
        }
        self.mark_dirty();
        true
    }

    /// Set the guide on one view; a closed view or an overlay refuses it.
    fn set_guide_view(&mut self, at: TabSlot, enabled: bool) -> bool {
        let guided = self.view_mut(at).filter(|view| !view.descriptor.overlay);
        guided
            .map(|view| view.mouse_vertical_line = enabled)
            .is_some()
    }

    /// The pane a native call addresses.
    fn native_pane(&self, target: &wire::Target) -> Result<PaneAt, IndicatorRefusal> {
        let tab = target.tab_id.get();
        let found = self.locate(tab, target.pane_id.get());
        found.ok_or(IndicatorRefusal::UnknownTabOrPane)
    }

    /// The saved indicators on `target`'s pane: slot, entry, and whether its
    /// view is live.
    ///
    /// # Errors
    ///
    /// The target names no open pane.
    pub fn native_saved(
        &self,
        target: &wire::Target,
    ) -> Result<Vec<(u64, SavedIndicator, bool)>, IndicatorRefusal> {
        let at = self.native_pane(target)?;
        let pane = self.panes.pane(at).ok_or(IndicatorRefusal::UnknownPane)?;
        let slots = self.registry.layout_slots_at(at.0, at.1);
        let saved = slots.iter().filter_map(|slot| {
            let owner = self.slot_at(at, *slot)?;
            let entry = saved_entry(&self.panes, self.registry, self.store, owner)?.clone();
            let mut views = pane.views.all().iter();
            let live = views.any(|v| v.slot == *slot && v.error.is_none());
            Some((slot.0, entry, live))
        });
        Ok(saved.collect())
    }

    /// Apply a prepared native edit; answers the slot it landed on.
    ///
    /// # Errors
    ///
    /// The target, its slot or its view is gone.
    pub fn native_apply(
        &mut self,
        target: &wire::Target,
        slot: Option<u64>,
        edit: wire::Prepared,
    ) -> Result<u64, IndicatorRefusal> {
        let at = self.native_pane(target)?;
        if let wire::Prepared::Add(id) = edit {
            let kind = SavedKind::native(&id);
            let slot = self.add(at, &kind).ok_or(IndicatorRefusal::NotAttachable)?;
            let owner = self
                .slot_at(at, slot)
                .ok_or(IndicatorRefusal::UnknownOwner)?;
            self.mirror_add(owner, &kind);
            self.mark_dirty();
            return Ok(slot.0);
        }
        let slot = SlotId(slot.ok_or(IndicatorRefusal::MissingSlot)?);
        let owner = self
            .slot_at(at, slot)
            .ok_or(IndicatorRefusal::UnknownOwner)?;
        let edit = match edit {
            wire::Prepared::Inputs(values) => {
                self.panes.pane(at).ok_or(IndicatorRefusal::UnknownPane)?;
                let command = IndicatorCommand::SetInputs {
                    slot,
                    values: values.clone(),
                    declared: Vec::new(),
                };
                self.panes.send(at, command);
                IndicatorEdit::Inputs(owner, values)
            }
            wire::Prepared::Style(plot, style) => {
                let view = self.view_mut(owner).ok_or(IndicatorRefusal::ViewClosed)?;
                let color = style
                    .color
                    .map(|c| quantick_indicators::Rgba8::new(c[0], c[1], c[2], c[3]));
                let over = PlotOverride {
                    visible: style.visible,
                    color,
                    width: style.width,
                };
                view.style.set(plot, over);
                IndicatorEdit::Style(owner)
            }
            wire::Prepared::Hidden(hidden) => {
                let view = self.view_mut(owner).ok_or(IndicatorRefusal::ViewClosed)?;
                view.hidden = hidden;
                IndicatorEdit::Hidden(owner)
            }
            wire::Prepared::Remove => IndicatorEdit::Remove(owner),
            wire::Prepared::Add(_) => quantick_engine::invariant::broken("add dispatched above"),
        };
        self.apply(edit);
        Ok(slot.0)
    }
}

/// The strip layout the pane's own entries live in.
fn own_layout(panes: &impl PaneReads, store: &LayoutStore, at: PaneAt) -> LayoutId {
    let named = panes.pane(at).and_then(|pane| pane.named);
    store.session().resolve_layout(named)
}

/// The strip layout the pane at `at` shows, as its header and the strip read
/// it; the book's default for a pane that is not there.
pub fn strip_layout(panes: &impl PaneReads, store: &LayoutStore, at: PaneAt) -> LayoutId {
    let named = panes.pane(at).and_then(|pane| pane.named);
    store.session().strip_layout_of(named)
}

/// The indicators the pane at `at` shows, or would show, on strip layout
/// `layout`; none for a pane that is not there.
pub fn shown_count(
    panes: &impl PaneReads,
    store: &LayoutStore,
    at: PaneAt,
    layout: LayoutId,
) -> usize {
    panes
        .pane(at)
        .map_or(0, |pane| store.session().shown_count(pane.id, layout))
}

/// The origin pane's layout and the index of the slot in it — the two
/// coordinates every mirror writes to; `None` for a slot off the layout or
/// an origin that is not the pane it names.
fn edit_coordinates(
    panes: &impl PaneReads,
    registry: &IndicatorRegistry,
    store: &LayoutStore,
    origin: TabSlot,
) -> Option<(LayoutId, usize)> {
    let at = (origin.tab, origin.side);
    if origin.workspace != panes.workspace() || panes.pane(at)?.id != origin.pane {
        return None;
    }
    let slots = registry.layout_slots_at(origin.tab, origin.side);
    let index = mirror::layout_index(&slots, &origin.slot)?;
    Some((own_layout(panes, store, at), index))
}

/// The durable entry behind `owner`, never a live preview.
fn saved_entry<'s>(
    panes: &impl PaneReads,
    registry: &IndicatorRegistry,
    store: &'s LayoutStore,
    owner: TabSlot,
) -> Option<&'s SavedIndicator> {
    let (layout, index) = edit_coordinates(panes, registry, store, owner)?;
    store.book().get(layout)?.indicators.get(index)
}

pub(crate) fn view_at(panes: &impl PaneReads, at: TabSlot) -> Option<&IndicatorView> {
    let pane = panes.pane((at.tab, at.side))?;
    pane.views.all().iter().find(|view| view.slot == at.slot)
}

/// The inputs script `name`'s saved values are ordered by: the order
/// remembered, else what a view running the file declares, else what one
/// still on an older version does. `None` before any view has answered.
fn saved_order(
    panes: &impl PaneReads,
    registry: &IndicatorRegistry,
    orders: &InputOrders,
    name: &str,
) -> Option<Vec<InputSpec>> {
    if let Some(ordered) = orders.get(name) {
        return Some(ordered.to_vec());
    }
    let views = (registry.script_slots(name)).filter_map(|owner| view_at(panes, owner));
    let declaring = views.filter(|view| !view.descriptor.inputs.is_empty());
    let running = declaring.min_by_key(|view| view.stale.is_some())?;
    Some(running.descriptor.inputs.clone())
}

/// [`saved_order`] of the script `owner` runs, when it is JavaScript: any
/// other kind's saved values are in its view's own order.
fn saved_order_of(
    panes: &impl PaneReads,
    registry: &IndicatorRegistry,
    orders: &InputOrders,
    owner: TabSlot,
) -> Option<Vec<InputSpec>> {
    match registry.kind(owner)? {
        SavedKind::Script { name } if is_javascript(name) => {
            saved_order(panes, registry, orders, name)
        }
        _ => None,
    }
}

/// [`saved_inputs`] in the order `view`, `owner`'s own, declares its inputs.
/// The view shows the version before the last save until its worker answers,
/// and the saved values are already in the new version's order: each goes to
/// its input's name, and an input only the view has keeps what it runs with.
pub fn saved_inputs_for(
    panes: &impl PaneReads,
    registry: &IndicatorRegistry,
    store: &LayoutStore,
    orders: &InputOrders,
    (owner, view): (TabSlot, &IndicatorView),
) -> Option<Vec<InputValue>> {
    let saved = saved_inputs(panes, registry, store, owner)?;
    let declared = &view.descriptor.inputs;
    let ordered = saved_order_of(panes, registry, orders, owner);
    Some(match ordered.filter(|ordered| ordered != declared) {
        // No value was saved: every input is at its default.
        Some(_) if saved.is_empty() => saved,
        Some(ordered) => {
            let running: Vec<_> = view.input_values.iter().cloned().map(Some).collect();
            carry_by_name(&ordered, &saved, declared, &running)
        }
        None => saved,
    })
}

/// Read the same durable values materialisation uses, never a live preview.
pub fn saved_inputs(
    panes: &impl PaneReads,
    registry: &IndicatorRegistry,
    store: &LayoutStore,
    owner: TabSlot,
) -> Option<Vec<InputValue>> {
    let entry = saved_entry(panes, registry, store, owner)?;
    Some(mirror::saved_inputs(&entry.inputs, SavedInput::to_value).into_values())
}
