//! The collection: every indicator the UI knows about, in add order, and
//! the worker deltas that keep it in step.

use std::sync::Arc;

use quantick_indicators::{ObjectSnapshot, Rgba8, resolve_bar_paint};

use crate::indicator_session::{
    FileCheck, IndicatorEvent, IndicatorSource, SlotId, unloaded_script_events,
};

use crate::price_view::PriceView;

use super::{IndicatorView, MAX_PANES, PaneSizing};

/// Every indicator the UI knows about, in add order, plus the slot counter.
#[derive(Default)]
pub struct IndicatorViews {
    pub(super) views: Vec<IndicatorView>,
    next_slot: u64,
    /// Kind of each slot whose first delta has not arrived yet: the worker's `Rebuilt`
    /// event knows nothing about the constructor, so the add path parks it here.
    pending_kinds: std::collections::BTreeMap<SlotId, Arc<str>>,
    /// Slots whose rows a rebuild already answered, so a script that cannot reach
    /// `bars` is not rebuilt once a frame for ever, nor hides a later drift beside it.
    row_drift_answered: std::collections::BTreeSet<SlotId>,
    /// The order-flow data kinds each slot reads, as its worker last said.
    reading: std::collections::BTreeMap<SlotId, Vec<&'static str>>,
    /// What each script slot's file did over this chart's history, last time.
    checks: std::collections::BTreeMap<SlotId, FileCheck>,
    /// The slots checked since [`Self::take_checked`] last asked.
    checked: std::collections::BTreeSet<SlotId>,
}

impl IndicatorViews {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserve a slot id for an add command about to be sent, remembering
    /// which constructor it answers to (see [`IndicatorView::kind`]).
    pub fn allocate_slot(&mut self, kind: impl AsRef<str>) -> SlotId {
        let slot = SlotId(self.next_slot);
        self.next_slot += 1;
        self.pending_kinds.insert(slot, Arc::from(kind.as_ref()));
        slot
    }

    /// Show the library script `name`, which never reached the worker, as an error
    /// slot titled `title`, carrying its healthy kind so a fixed reload keeps its drawings.
    pub fn show_unloaded_script(&mut self, name: &str, title: String, message: String) -> SlotId {
        let slot = self.allocate_slot(IndicatorSource::script_kind_id(name));
        for event in unloaded_script_events(slot, title, message) {
            self.apply(event);
        }
        slot
    }

    /// The lowest ordinal no live view of `kind` is using.
    ///
    /// Lowest free, not a count: two live panes of one kind never share a key,
    /// and a re-added pane reclaims the removed one's ordinal.
    fn free_ordinal(&self, kind: &str) -> u8 {
        let mut taken: Vec<u8> = self
            .views
            .iter()
            .filter(|view| &*view.kind == kind)
            .map(|view| view.ordinal)
            .collect();
        taken.sort_unstable();
        let mut ordinal = 0u8;
        for used in taken {
            if used == ordinal {
                ordinal = ordinal.saturating_add(1);
            } else if used > ordinal {
                break;
            }
        }
        ordinal
    }

    /// Apply one worker delta. Events for slots the UI already removed are
    /// dropped silently: commands and events cross on the channel, and the remove wins.
    pub fn apply(&mut self, event: IndicatorEvent) {
        match event {
            IndicatorEvent::Rebuilt {
                slot,
                descriptor,
                columns,
                bar_paint,
                inputs,
                rows,
                stale,
            } => {
                if let Some(view) = self.view_mut(slot) {
                    view.label = IndicatorView::label_of(&descriptor);
                    view.descriptor = descriptor;
                    view.columns = columns;
                    view.rows = rows;
                    view.bar_paints = bar_paint;
                    view.input_values = inputs;
                    view.preview = None;
                    view.error = None;
                    // Mirrored from the worker, not cleared: it survives a rebuild.
                    view.stale = stale;
                } else {
                    // A first answer for a slot nobody parked a kind for is
                    // an add the UI already removed (a layout switch); the
                    // remove wins, so no ghost view is born here.
                    let Some(kind) = self.pending_kinds.remove(&slot) else {
                        return;
                    };
                    let ordinal = self.free_ordinal(&kind);
                    self.views.push(IndicatorView {
                        slot,
                        kind,
                        ordinal,
                        label: IndicatorView::label_of(&descriptor),
                        descriptor,
                        columns,
                        rows,
                        bar_paints: bar_paint,
                        preview: None,
                        error: None,
                        hidden: false,
                        mouse_vertical_line: false,
                        objects: ObjectSnapshot::default(),
                        input_values: inputs,
                        stale,
                        scale: PriceView::new(),
                        sizing: PaneSizing::Auto,
                        style: crate::indicator_style::StyleOverride::default(),
                        inks: Vec::new(),
                        last_auto: None,
                    });
                }
            }
            IndicatorEvent::Appended { slot, row, paint } => {
                if let Some(view) = self.view_mut(slot) {
                    for (column, value) in view.columns.iter_mut().zip(&row) {
                        column.push(*value);
                    }
                    if let Some(color) = paint {
                        // Filled in only now, so a chart where nothing paints
                        // never allocates the channel.
                        view.bar_paints.resize(view.rows, None);
                        view.bar_paints.push(Some(color));
                    }
                    view.rows += 1;
                    // The old preview described the bar that just closed;
                    // drawing it one slot further right would be a lie. The
                    // next Preview event replaces it within the same batch.
                    view.preview = None;
                }
            }
            IndicatorEvent::Preview { slot, frame } => {
                if let Some(view) = self.view_mut(slot) {
                    view.preview = frame;
                }
            }
            IndicatorEvent::Error { slot, error } => {
                if let Some(view) = self.view_mut(slot) {
                    view.error = Some(error);
                    view.preview = None;
                }
            }
            IndicatorEvent::Objects { slot, objects } => {
                if let Some(view) = self.view_mut(slot) {
                    view.objects = objects;
                }
            }
            IndicatorEvent::ReloadFailed { slot, message } => {
                if let Some(view) = self.view_mut(slot) {
                    view.stale = Some(message);
                }
            }
            IndicatorEvent::Reads { slot, kinds } => {
                self.reading.insert(slot, kinds);
            }
            IndicatorEvent::Checked { slot, check } => {
                // The remove wins here too.
                if self.view_mut(slot).is_some() {
                    self.checks.insert(slot, check);
                    self.checked.insert(slot);
                }
            }
        }
    }

    /// Whether a slot still on the pane reads the order-flow data `kind`.
    #[must_use]
    pub fn reads(&self, kind: &str) -> bool {
        (self.reading.iter()).any(|(slot, kinds)| {
            kinds.contains(&kind) && self.views.iter().any(|view| view.slot == *slot)
        })
    }

    /// What the file behind `slot` last did over this chart's history.
    #[must_use]
    pub fn file_check(&self, slot: SlotId) -> Option<&FileCheck> {
        self.checks.get(&slot)
    }

    /// The slots whose file was checked since the last call.
    pub fn take_checked(&mut self) -> std::collections::BTreeSet<SlotId> {
        std::mem::take(&mut self.checked)
    }

    pub fn view_mut(&mut self, slot: SlotId) -> Option<&mut IndicatorView> {
        self.views.iter_mut().find(|v| v.slot == slot)
    }

    /// Whether any visible indicator paints candles at all: one question per frame,
    /// the whole cost of the feature on a chart where nothing paints.
    pub fn paints_any(&self) -> bool {
        self.views.iter().any(|view| {
            !view.hidden
                && (!view.bar_paints.is_empty()
                    || view.preview.as_ref().is_some_and(|f| f.paint.is_some()))
        })
    }

    /// The candle paint for one committed bar across every visible indicator, through
    /// [`resolve_bar_paint`] like the backtest and the bot, so both see the same colours.
    pub fn bar_paint(&self, row: usize) -> Option<Rgba8> {
        resolve_bar_paint(self.views.iter().map(|view| view.bar_paint(row)))
    }

    /// The same, for the bar that is forming.
    pub fn forming_paint(&self) -> Option<Rgba8> {
        resolve_bar_paint(self.views.iter().map(IndicatorView::forming_paint))
    }

    /// The paint of one drawn slot, which past a certain zoom folds several bars
    /// (`resample::for_each_group`). The newest painted bar of the fold wins, so a mark
    /// stays visible when zoomed out; `includes_forming` puts the forming bar newest.
    /// The colour describes one bar of the slot, not the folded candle.
    pub fn slot_paint(
        &self,
        rows: std::ops::Range<usize>,
        includes_forming: bool,
    ) -> Option<Rgba8> {
        if includes_forming && let Some(paint) = self.forming_paint() {
            return Some(paint);
        }
        rows.rev().find_map(|row| self.bar_paint(row))
    }

    /// The rows of the first healthy view that disagrees with the chart's `bars`,
    /// unless a rebuild has already answered this disagreement.
    /// Values are looked up by bar number, so drifted rows land on the wrong candles.
    /// Only meaningful against a settled worker: mid-flight the views are honestly behind.
    pub fn row_drift(&mut self, bars: usize) -> Option<usize> {
        let in_step: Vec<SlotId> = self
            .row_drift_answered
            .iter()
            .copied()
            .filter(|slot| {
                self.views
                    .iter()
                    .find(|view| view.slot == *slot)
                    .is_none_or(|view| view.rows == bars)
            })
            .collect();
        for slot in in_step {
            self.row_drift_answered.remove(&slot);
        }
        self.unanswered_drift(bars).map(|view| view.rows)
    }

    fn unanswered_drift(&self, bars: usize) -> Option<&IndicatorView> {
        self.views.iter().find(|view| {
            view.error.is_none()
                && view.rows != bars
                && !self.row_drift_answered.contains(&view.slot)
        })
    }

    /// The rows of a settled worker that still disagree, in which case the caller
    /// owes one rebuild; said once per disagreement.
    pub fn answer_row_drift(&mut self, bars: usize) -> Option<usize> {
        let rows = self.row_drift(bars)?;
        let drifted: Vec<SlotId> = self
            .views
            .iter()
            .filter(|view| view.error.is_none() && view.rows != bars)
            .map(|view| view.slot)
            .collect();
        self.row_drift_answered.extend(drifted);
        Some(rows)
    }

    /// Drop a slot UI-side (the worker gets the Remove command separately).
    pub fn remove(&mut self, slot: SlotId) {
        self.views.retain(|v| v.slot != slot);
        self.pending_kinds.remove(&slot);
        self.checks.remove(&slot);
        self.checked.remove(&slot);
    }

    /// Prepend `added` unknown rows to every column, keeping the views aligned with
    /// bars that just grew at the front until the worker's rebuild arrives a round-trip
    /// later. `NaN` renders as a gap, which is what "not computed yet" means.
    pub fn shift_rows(&mut self, added: usize) {
        if added == 0 {
            return;
        }
        for view in &mut self.views {
            for column in &mut view.columns {
                column.splice(0..0, std::iter::repeat_n(f64::NAN, added));
            }
            // The paint channel shares the bar numbers, so it shifts too.
            if !view.bar_paints.is_empty() {
                view.bar_paints
                    .splice(0..0, std::iter::repeat_n(None, added));
            }
            view.rows += added;
            // The forming bar moved with the candles; its frame is stale.
            view.preview = None;
        }
    }

    /// Flip the render-side eye toggle.
    pub fn toggle_hidden(&mut self, slot: SlotId) {
        if let Some(view) = self.view_mut(slot) {
            view.hidden = !view.hidden;
        }
    }

    /// All views, in add order (for the manager UI).
    pub fn all(&self) -> &[IndicatorView] {
        &self.views
    }

    /// Every view takes the plot inks of `theme`, this frame's surface.
    pub fn paint_on(&mut self, theme: &quantick_appearance::ResolvedTheme) {
        for view in &mut self.views {
            view.paint_on(theme);
        }
    }

    /// Overlay indicators that should draw on the price chart right now.
    pub fn visible_overlays(&self) -> impl Iterator<Item = &IndicatorView> {
        self.views
            .iter()
            .filter(|v| v.descriptor.overlay && !v.hidden && v.error.is_none())
    }

    /// Pane indicators that get a pane right now, capped at [`MAX_PANES`].
    pub fn visible_panes(&self) -> impl Iterator<Item = &IndicatorView> {
        self.views
            .iter()
            .filter(|v| is_visible_pane(v))
            .take(MAX_PANES)
    }

    /// What the layout needs to carve the pane band: one sizing per visible pane, top
    /// to bottom, handed over whole because the heights are one decision. Written into
    /// a caller-owned array to avoid allocating per frame; returns the slice written.
    pub fn pane_sizing<'a>(&self, buffer: &'a mut [PaneSizing; MAX_PANES]) -> &'a [PaneSizing] {
        let mut count = 0;
        for view in self.visible_panes() {
            buffer[count] = view.sizing;
            count += 1;
        }
        &buffer[..count]
    }

    /// The same panes, in the same order, mutable, for the renderer's fitted range and
    /// the axis gesture's scale.
    pub fn visible_panes_mut(&mut self) -> impl Iterator<Item = &mut IndicatorView> {
        self.views
            .iter_mut()
            .filter(|v| is_visible_pane(v))
            .take(MAX_PANES)
    }
}

/// Whether this indicator gets a pane of its own right now.
///
/// One predicate for both iterators: `plot_split` carves bands from
/// `visible_panes().count()` and the input pass walks `visible_panes_mut()`, both
/// zipped against the same rects, so a condition in only one would misalign them.
pub fn is_visible_pane(view: &IndicatorView) -> bool {
    !view.descriptor.overlay && !view.hidden && view.error.is_none()
}
