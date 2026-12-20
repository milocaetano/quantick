//! Sealed bars' heat from frames painted before, kept so a stretch the frame
//! on screen was not built over still shows the heat already seen there.
//!
//! Contract: a fast drag outruns the book worker, and the frame on screen
//! covers only the slots it was built over. A sealed bar's heat never changes
//! once drawn, so the tile an earlier frame held for it ([`HeatTile`](quantick_orderflow::projection::HeatTile)) is
//! that bar's heat wherever the bar has moved: [`HeatBackdrop`] keeps the
//! recent tiles by bar, and the depth pass paints them on the bar's slot and
//! the axis painted now, where the stretch would otherwise read as loading
//! ([`super::uncovered::Uncovered::Remembered`]). A tile is matched by its
//! bar's open and the next bar's open, so a bar of another series or bar
//! type never takes one. The newest bars, not sealed yet, have no tile: the
//! last frame that reached them lends its bands for them, cut to them, as
//! that frame drew them (a forming bar may have grown since; the next frame
//! redraws it). A new market clears everything kept. Owner: the pane that sends requests and receives
//! frames, which notes each request's bars ([`HeatBackdrop::note_bars`]) and
//! each frame it paints ([`HeatBackdrop::keep`]).

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use quantick_appearance::scene::Quads;
use quantick_orderflow::HeatmapCell;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::projection::{MarketTransform, PriceWindow};

use super::heatmap::push_heat_cell;
use crate::flow_geometry::ProjectedLayout;

/// The most sealed bars kept: those nearest the bars last requested stay.
/// A few screens of bars at any zoom a drag reaches in one worker build.
pub const BACKDROP_TILES: usize = 1024;

/// One sealed bar's bands as a frame held them.
#[derive(Debug, Clone)]
struct Kept {
    /// The next bar's open: the bar's sealed stretch ends there.
    sealed_end_ms: i64,
    /// The bands, `x` in fractions of the sealed stretch.
    cells: Arc<Vec<HeatmapCell>>,
    /// The price rows the bands were placed on.
    window: Option<PriceWindow>,
}

/// The sealed bars' tiles of recent frames, by bar open, the newest bars'
/// bands as the last frame on them drew them, and the bars the pane last
/// requested, which name the bar each slot draws.
#[derive(Default)]
pub struct HeatBackdrop {
    tiles: BTreeMap<i64, Kept>,
    /// The last frame kept that reached the newest bar: the bands of its
    /// bars past the sealed ones, which no tile holds.
    live: Option<Arc<VisibleOrderflow>>,
    /// The frame last kept: a frame painted again keeps nothing twice.
    last: Option<Arc<VisibleOrderflow>>,
    /// Global slot of the first bar requested.
    first_slot: usize,
    /// Each requested bar's open, in slot order.
    opens: Vec<i64>,
}

impl HeatBackdrop {
    /// The bars the pane requested: global slot `first_slot` opens at the
    /// first of `opens`, each next slot at the next.
    pub fn note_bars(&mut self, first_slot: usize, opens: impl IntoIterator<Item = i64>) {
        self.first_slot = first_slot;
        self.opens.clear();
        self.opens.extend(opens);
    }

    /// Keep the sealed bars' tiles `frame` holds, and the frame itself when
    /// it reached the newest bar, then forget the bars farthest from those
    /// last requested past [`BACKDROP_TILES`].
    pub fn keep(&mut self, frame: &Arc<VisibleOrderflow>) {
        if self
            .last
            .as_ref()
            .is_some_and(|last| Arc::ptr_eq(last, frame))
        {
            return;
        }
        self.last = Some(Arc::clone(frame));
        if frame.on_newest_bar {
            self.live = Some(Arc::clone(frame));
        }
        let window = frame.projection.price_window;
        for tile in frame.projection.tiles.iter() {
            let (open_ms, sealed_end_ms) = tile.bar_ms;
            let cells = Arc::clone(&tile.cells);
            let kept = Kept {
                sealed_end_ms,
                cells,
                window,
            };
            self.tiles.insert(open_ms, kept);
        }
        let middle = self.opens.get(self.opens.len() / 2).copied();
        while self.tiles.len() > BACKDROP_TILES {
            let (Some((&first, _)), Some((&last, _))) =
                (self.tiles.first_key_value(), self.tiles.last_key_value())
            else {
                break;
            };
            let middle = middle.unwrap_or(last);
            let far = if middle.abs_diff(first) > middle.abs_diff(last) {
                first
            } else {
                last
            };
            self.tiles.remove(&far);
        }
    }

    /// Forget every band kept: their colours or rows no longer hold.
    pub fn clear(&mut self) {
        *self = Self {
            first_slot: self.first_slot,
            opens: std::mem::take(&mut self.opens),
            ..Self::default()
        };
    }

    /// Whether bands are kept for the bar global slot `slot` draws.
    #[must_use]
    pub fn holds(&self, slot: usize) -> bool {
        self.kept(slot).is_some()
            || self
                .live_slots()
                .is_some_and(|(slots, _)| slots.contains(&slot))
    }

    /// The tile kept for the bar `slot` draws: its open and the next bar's
    /// open, as last requested, both match one kept. The newest bar has no
    /// next one and no tile: the kept live frame lends its bands.
    fn kept(&self, slot: usize) -> Option<&Kept> {
        let at = slot.checked_sub(self.first_slot)?;
        let (open, next) = (self.opens.get(at)?, self.opens.get(at + 1)?);
        self.tiles
            .get(open)
            .filter(|kept| kept.sealed_end_ms == *next)
    }

    /// The global slots of the kept live frame's bars past its last tile, up
    /// to its newest bar, while that tile's bar is where the last request
    /// put it, and the frame.
    fn live_slots(&self) -> Option<(Range<usize>, &VisibleOrderflow)> {
        let live = self.live.as_deref()?;
        let last = live.projection.tiles.last()?;
        let sealed = live.first_bar_index + (last.slot.0 * live.slot_count as f64).round() as usize;
        let at = sealed.checked_sub(self.first_slot)?;
        let bar = (self.opens.get(at), self.opens.get(at + 1));
        if bar != (Some(&last.bar_ms.0), Some(&last.bar_ms.1)) {
            return None;
        }
        let bar_slots = live.slot_count - usize::from(live.live_edge.is_some());
        Some((sealed + 1..live.first_bar_index + bar_slots, live))
    }

    /// The kept bands of the bars in `slots` onto `mesh`, each on its bar's
    /// slot of `layout` and moved onto `axis`, the price axis painted now.
    pub(super) fn paint(
        &self,
        mesh: &mut Quads,
        slots: Range<usize>,
        (layout, axis): (ProjectedLayout<'_>, (f64, f64)),
        style: &OrderflowRenderStyle,
    ) {
        for slot in slots.clone() {
            let Some(kept) = self.kept(slot) else {
                continue;
            };
            let transform = MarketTransform::IDENTITY.onto_axis_from(kept.window, axis);
            let bar = ProjectedLayout {
                first_bar_index: slot,
                slot_count: 1,
                lane_width_px: 0.0,
                lane_only: false,
                tape_geometry: None,
                ..layout
            }
            .with_transform(transform);
            for cell in kept.cells.iter() {
                push_heat_cell(mesh, cell, bar, style, (false, false));
            }
        }
        let Some((live_slots, live)) = self.live_slots() else {
            return;
        };
        // A bar sealed since the live frame was built paints from its tile.
        let shown = slots.start.max(live_slots.start)..slots.end.min(live_slots.end);
        let shown = shown.start.max(
            (shown.clone())
                .rev()
                .find(|&slot| self.kept(slot).is_some())
                .map_or(0, |slot| slot + 1),
        )..shown.end;
        if shown.is_empty() {
            return;
        }
        // Its bands are on its own slots: cut to the bars shown here.
        let count = live.slot_count as f64;
        let at = |slot: usize| (slot - live.first_bar_index) as f64 / count;
        let (from, to) = (at(shown.start), at(shown.end));
        // Bars only: no lane, so a lane band cut to the bars draws nothing.
        let frame = ProjectedLayout {
            first_bar_index: live.first_bar_index,
            slot_count: live.slot_count,
            lane_width_px: 0.0,
            lane_only: false,
            tape_geometry: None,
            ..layout
        }
        .on_frame(live, Some(axis));
        for cell in live.projection.cells.iter() {
            let (x0, x1) = (cell.x0.max(from), cell.x1.min(to));
            if x1 > x0 && !cell.current_book && cell.lead_span.is_none() {
                let cut = HeatmapCell {
                    x0,
                    x1,
                    ..cell.clone()
                };
                push_heat_cell(mesh, &cut, frame, style, (false, false));
            }
        }
    }
}

#[cfg(test)]
#[path = "backdrop_tests.rs"]
mod tests;
