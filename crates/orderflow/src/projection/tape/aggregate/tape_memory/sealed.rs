//! The groups a pane sealed, by chunk of market time: one store the live
//! tape writes as its dots leave the window and a held tape reads.
//!
//! Contract: a group is kept under the chunk ([`bubble_chunk_ms`]) of its
//! first native window, whole, so a group that crosses a chunk's edge is
//! drawn once and never cut. Its membership never changes afterwards, but
//! for a print that arrives late in one of its cells and for eviction. A
//! chunk no live tape grouped is grouped once, when its cells arrive
//! ([`TapeDotMemory::project_held`]): then a group on either
//! side of its edges may join one across, and no two of one side join. The
//! drawn zoom level ([`Zoom`]) and the last [`KEPT_LEVELS`] keep their own,
//! at most [`MAX_SEALED_CELLS`] cells each, the farthest from the window out
//! first. A zoom of the live tape regroups nothing: it carries the groups on
//! screen along, and those leave with it instead of being sealed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rust_decimal::Decimal;

use super::{Group, NativeKey, TapeDotFrame, TapeDotMemory, TapeDotView, TapeSource, updates};
use crate::config::{BubbleStyle, LiveLaneStyle};
use crate::interaction::AggressionCluster;
use crate::projection::bubble_chunks::bubble_chunk_ms;
use crate::projection::constants::MAX_SEALED_CELLS;
use crate::projection::dots::window_start;
use crate::projection::tape::TapeReference;
use crate::projection::tape_group::merge_groups;
use crate::projection::tiers::aggression_primitive;
use crate::projection::{AggressionPrimitive, DotSizing, TapeDotGeometry, draws_bubble};

/// The zoom levels a pane keeps beside the one drawn.
const KEPT_LEVELS: usize = 2;

/// How much wider or narrower a millisecond may be drawn within one level.
const ZOOM_BAND: f32 = 1.25;

/// What time is grouped once under: the native window, and the pixels a
/// millisecond it was first drawn at. A stable size at a typed full quantity
/// groups alike at any width.
#[derive(Debug, Clone, Copy)]
pub(super) struct Zoom {
    dot_window_ms: i64,
    px_per_ms: Option<f32>,
}

impl Zoom {
    pub(super) fn of(view: TapeDotView, sizing: DotSizing, lane: &LiveLaneStyle) -> Self {
        let stable = lane.stable_size && sizing.typed_full.is_some();
        Self {
            dot_window_ms: view.dot_window_ms,
            px_per_ms: (!stable).then(|| view.geometry.width_px / view.window_ms as f32),
        }
    }

    /// Whether `other` draws the groups of this level.
    pub(super) fn shares(self, other: Self) -> bool {
        self.dot_window_ms == other.dot_window_ms
            && match (self.px_per_ms, other.px_per_ms) {
                (Some(a), Some(b)) => (1.0 / ZOOM_BAND..=ZOOM_BAND).contains(&(a / b)),
                (a, b) => a.is_none() && b.is_none(),
            }
    }
}

#[derive(Debug, Clone, Default)]
struct SealedChunk {
    groups: Vec<Group>,
    /// The last native window any of its groups holds.
    until_ms: i64,
}

impl SealedChunk {
    fn cells(&self) -> usize {
        self.groups.iter().map(|group| group.sources.len()).sum()
    }
}

/// One zoom level's sealed groups.
#[derive(Debug, Clone, Default)]
pub(super) struct SealedGroups {
    chunks: BTreeMap<i64, Arc<SealedChunk>>,
    /// The cells a held tape last grouped each chunk around it from.
    read: BTreeMap<i64, Arc<[AggressionCluster]>>,
}

/// A zoom level set aside: its groups, and the ones still open when the
/// tape left it.
#[derive(Debug, Clone)]
pub(super) struct KeptLevel {
    zoom: Zoom,
    sealed: SealedGroups,
    frontier: Vec<Group>,
    merged_through: Option<i64>,
}

/// The market time around a window a held tape groups and a trim leaves:
/// one window on either side.
fn around(view: TapeDotView) -> (i64, i64) {
    let window_ms = view.window_ms;
    let from_ms = view.now_ms.saturating_sub(window_ms.saturating_mul(2));
    (from_ms, view.now_ms.saturating_add(window_ms))
}

fn chunk_of(time_ms: i64, dot_window_ms: i64) -> i64 {
    let chunk_ms = bubble_chunk_ms(dot_window_ms);
    time_ms.div_euclid(chunk_ms) * chunk_ms
}

impl SealedGroups {
    fn insert(&mut self, group: Group, dot_window_ms: i64) {
        let chunk = chunk_of(group.first_key().0, dot_window_ms);
        let sealed = Arc::make_mut(self.chunks.entry(chunk).or_default());
        sealed.until_ms = sealed.until_ms.max(group.last_key().0);
        sealed.groups.push(group);
    }

    /// The groups of the chunks that reach into `[from_ms, until_ms]`.
    pub(super) fn between(&self, from_ms: i64, until_ms: i64) -> impl Iterator<Item = &Group> {
        (self.chunks.range(..=until_ms))
            .filter(move |(_, chunk)| chunk.until_ms >= from_ms)
            .flat_map(|(_, chunk)| &chunk.groups)
    }

    /// Take out the groups in `[from_ms, until_ms]` that `wanted` names.
    fn take(
        &mut self,
        (from_ms, until_ms): (i64, i64),
        wanted: impl Fn(&Group) -> bool,
    ) -> Vec<Group> {
        let mut taken = Vec::new();
        for (_, chunk) in self.chunks.range_mut(..=until_ms) {
            if chunk.until_ms >= from_ms && chunk.groups.iter().any(&wanted) {
                let chunk = Arc::make_mut(chunk);
                taken.extend(chunk.groups.extract_if(.., |group| wanted(group)));
            }
        }
        self.chunks.retain(|_, chunk| !chunk.groups.is_empty());
        taken
    }

    /// Update the groups that own any of `incoming`, taking those cells out.
    fn update(&mut self, incoming: &mut BTreeMap<NativeKey, &AggressionPrimitive>) {
        let Some((from_ms, until_ms)) = (incoming.first_key_value())
            .zip(incoming.last_key_value())
            .map(|((first, _), (last, _))| (first.0, last.0))
        else {
            return;
        };
        for (_, chunk) in self.chunks.range_mut(..=until_ms) {
            if chunk.until_ms < from_ms {
                continue;
            }
            let mut updated: Vec<(usize, Group)> = Vec::new();
            for (index, group) in chunk.groups.iter().enumerate() {
                let mut next = None;
                for (key, held) in &group.sources {
                    if let Some(fact) = incoming.remove(key)
                        && updates(held, fact, true)
                    {
                        let next: &mut Group = next.get_or_insert_with(|| group.clone());
                        next.sources
                            .insert(*key, super::normalized_native_fact(fact));
                    }
                }
                updated.extend(next.map(|next| (index, next)));
            }
            if updated.is_empty() {
                continue;
            }
            let chunk = Arc::make_mut(chunk);
            for (index, mut group) in updated {
                group.refresh();
                chunk.groups[index] = group;
            }
        }
    }

    /// Drop the cells at or before `horizon`.
    pub(super) fn evict_through(&mut self, horizon: i64, dot_window_ms: i64) {
        self.read.retain(|chunk, _| *chunk > horizon);
        self.strip((i64::MIN, horizon), dot_window_ms, |key| key.0 <= horizon);
    }

    /// Take the cells `gone` names out of the groups in `span`.
    fn strip(&mut self, span: (i64, i64), dot_window_ms: i64, gone: impl Fn(&NativeKey) -> bool) {
        for mut group in self.take(span, |group| group.sources.keys().any(&gone)) {
            group.sources.retain(|key, _| !gone(key));
            if !group.sources.is_empty() {
                group.refresh();
                self.insert(group, dot_window_ms);
            }
        }
    }

    /// Have the cells of `[from_ms, until_ms]` looked up again: some of
    /// their groups are gone.
    fn forget(&mut self, from_ms: i64, until_ms: i64) {
        // The chunk that holds `from_ms` starts at or before it.
        let first = (self.read.range(..=from_ms).next_back()).map_or(from_ms, |(at, _)| *at);
        self.read
            .retain(|chunk, _| !(first..=until_ms).contains(chunk));
    }

    /// Drop the chunks farthest from `[from_ms, until_ms]`, none that
    /// reaches into it, until at most `max_cells` cells are kept; whether
    /// any went.
    fn trim(&mut self, (from_ms, until_ms): (i64, i64), max_cells: usize) -> bool {
        let mut kept: usize = self.chunks.values().map(|chunk| chunk.cells()).sum();
        let away = |chunk: i64, last_ms: i64| (from_ms - last_ms).max(chunk - until_ms);
        let mut trimmed = false;
        while kept > max_cells {
            let ends = [self.chunks.first_key_value(), self.chunks.last_key_value()];
            let far = (ends.into_iter().flatten())
                .map(|(&chunk, sealed)| (away(chunk, sealed.until_ms), chunk))
                .max();
            let Some((_, far)) = far.filter(|(away, _)| *away > 0) else {
                break;
            };
            if let Some(chunk) = self.chunks.remove(&far) {
                kept -= chunk.cells();
                self.forget(far, chunk.until_ms);
            }
            trimmed = true;
        }
        trimmed
    }
}

impl TapeDotMemory {
    /// Native windows grouped, ever, live and held: drawing time already
    /// grouped on its zoom level adds none.
    #[must_use]
    pub fn grouped_windows(&self) -> u64 {
        self.grouped
    }

    /// Chunks of sealed groups the drawn zoom level keeps.
    #[must_use]
    pub fn sealed_chunk_count(&self) -> usize {
        self.sealed.chunks.len()
    }

    /// Move the groups `now_ms` no longer keeps in the live set to their
    /// chunks.
    pub(super) fn seal_expired(&mut self, now_ms: i64, view: TapeDotView, settled: bool) {
        let retained_ms = self.retained_ms.max(view.window_ms);
        let groups = if settled {
            &mut self.settled
        } else {
            &mut self.frontier
        };
        let mut sealed = false;
        for group in groups.extract_if(.., |group| !group.retained_at(now_ms, retained_ms)) {
            let (first, last) = (group.first_key().0, group.last_key().0);
            if self.carried_through.is_some_and(|through| first <= through) {
                self.sealed.forget(first, last);
                continue;
            }
            self.sealed.insert(group, view.dot_window_ms);
            sealed = true;
        }
        if sealed {
            (self.sealed).trim(around(view), MAX_SEALED_CELLS);
        }
    }

    /// Bring the sealed groups `view` keeps back to the live set, whose
    /// reread would group their cells a second time: those a new dot of
    /// `radius` can still reach stay open to it.
    pub(super) fn recall(&mut self, view: TapeDotView, radius: f32) {
        let retained_ms = self.retained_ms.max(view.window_ms);
        let span = (view.now_ms.saturating_sub(retained_ms), i64::MAX);
        let recalled =
            (self.sealed).take(span, |group| group.retained_at(view.now_ms, retained_ms));
        let open_from = view.now_ms - super::frontier_ms(view, radius);
        for group in recalled {
            if group.last_key().0 >= open_from {
                self.frontier.push(group);
            } else {
                self.settled.push(group);
            }
        }
    }

    /// Set the drawn zoom level aside and go on from the one `zoom` shares,
    /// empty when it is not kept.
    pub(super) fn switch_level(&mut self, zoom: Zoom) {
        if let Some(old) = self.zoom {
            self.seal_all(old.dot_window_ms, false);
        }
        self.ingested = None;
        self.retained_ms = 0;
        let frontier = std::mem::take(&mut self.frontier);
        let merged_through = self.merged_through.take();
        (self.frontier, self.merged_through) = self.open_level(zoom, frontier, merged_through);
    }

    /// Go on at the level of `zoom` with the live groups as they are drawn.
    pub(super) fn carry_live(&mut self, zoom: Zoom) {
        let live = || self.settled.iter().chain(&self.frontier);
        let drawn: BTreeSet<NativeKey> = live()
            .flat_map(|group| group.sources.keys().copied())
            .collect();
        let dot_ms = zoom.dot_window_ms;
        for group in self.open_level(zoom, Vec::new(), None).0 {
            self.sealed.insert(group, dot_ms);
        }
        if let (Some(first), Some(last)) = (drawn.first(), drawn.last()) {
            let span = (first.0, last.0);
            (self.sealed).strip(span, dot_ms, |key| drawn.contains(key));
            self.carried_through = Some(last.0);
        }
    }

    /// Keep the drawn level's sealed groups with its open ones and take out
    /// those of `zoom`, returning its open ones. Neither keeps which cells it
    /// read: a live zoom takes some of their groups away.
    fn open_level(
        &mut self,
        zoom: Zoom,
        frontier: Vec<Group>,
        merged_through: Option<i64>,
    ) -> (Vec<Group>, Option<i64>) {
        let mut sealed = std::mem::take(&mut self.sealed);
        sealed.read.clear();
        let kept = (self.levels.iter()).position(|level| level.zoom.shares(zoom));
        let kept = kept.map(|index| self.levels.remove(index));
        if let Some(old) = self.zoom.replace(zoom) {
            let level = KeptLevel {
                zoom: old,
                sealed,
                frontier,
                merged_through,
            };
            self.levels.insert(0, level);
            self.levels.truncate(KEPT_LEVELS);
        }
        let Some(level) = kept else {
            return (Vec::new(), None);
        };
        self.zoom = Some(level.zoom);
        self.sealed = level.sealed;
        (level.frontier, level.merged_through)
    }

    /// Drop the groups a live zoom carried here that the live window no
    /// longer showed: a held tape groups their time on this level.
    fn drop_carried(&mut self) {
        let (Some(through), Some(live)) = (self.carried_through.take(), self.epoch) else {
            return;
        };
        let left = |group: &mut Group| {
            group.first_key().0 <= through && !group.visible_at(live.now_ms, live.window_ms)
        };
        let settled = self.settled.extract_if(.., left);
        for group in settled.chain(self.frontier.extract_if(.., left)) {
            (self.sealed).forget(group.first_key().0, group.last_key().0);
            self.ingested = None;
        }
    }

    /// Seal the settled groups, and those still `open` when asked.
    fn seal_all(&mut self, dot_window_ms: i64, open: bool) {
        let mut groups = std::mem::take(&mut self.settled);
        if open {
            groups.append(&mut self.frontier);
        }
        for group in groups {
            self.sealed.insert(group, dot_window_ms);
        }
    }

    /// The frame of a tape held at `view.now_ms`: the groups of its window,
    /// live or sealed. `held`, the cells the worker read there, is grouped
    /// only where no group owns them yet; without it the tape draws what the
    /// pane grouped before.
    pub fn project_held(
        &mut self,
        held: Option<TapeSource<'_>>,
        view: TapeDotView,
        sizing: DotSizing,
        bubbles: &BubbleStyle,
        lane: &LiveLaneStyle,
        opening_bursts: &[i64],
    ) -> TapeDotFrame {
        if super::keys_native_cells(sizing, view) {
            self.drop_carried();
            self.prepare_epoch(view, Zoom::of(view, sizing, lane), false);
            if let Some(horizon) = view.evicted_through_ms {
                self.replace_facts(&mut BTreeMap::new(), Some(horizon), Some(i64::MAX), true);
                self.sealed.evict_through(horizon, view.dot_window_ms);
            }
            if let Some(source) = held {
                self.group_held(source, view, sizing, bubbles, lane, opening_bursts);
            }
        }
        self.draw_groups(&[], view, sizing, bubbles, opening_bursts, true)
    }

    /// Group the cells of `source`'s chunks that differ from those grouped
    /// last and that no group owns.
    fn group_held(
        &mut self,
        source: TapeSource<'_>,
        view: TapeDotView,
        sizing: DotSizing,
        bubbles: &BubbleStyle,
        lane: &LiveLaneStyle,
        opening_bursts: &[i64],
    ) {
        let dot_ms = view.dot_window_ms;
        let (floor, _) = source.reading();
        let (from_ms, until_ms) = around(view);
        let near = |chunk: i64| chunk <= until_ms && chunk + bubble_chunk_ms(dot_ms) > from_ms;
        self.sealed.read.retain(|chunk, _| near(*chunk));
        let mut facts = Vec::new();
        for cells in source.facts.clusters.shared() {
            let Some(first) = cells.first() else { continue };
            let chunk = chunk_of(first.first_timestamp_ms, dot_ms);
            if !near(chunk) {
                continue;
            }
            if (self.sealed.read.get(&chunk)).is_some_and(|read| Arc::ptr_eq(read, cells)) {
                continue;
            }
            self.sealed.read.insert(chunk, Arc::clone(cells));
            facts.extend(cells.iter().filter_map(|cell| {
                let window = window_start(cell.first_timestamp_ms, dot_ms);
                let kept = cell.quantity > Decimal::ZERO
                    && floor.shows(cell.quantity)
                    && view.evicted_through_ms.is_none_or(|at| window > at);
                let mark = kept.then(|| aggression_primitive(cell.clone(), 0.0, 0.0, 0.0, true))?;
                draws_bubble(source.style, &mark)
                    .then_some((NativeKey(window, mark.price_bucket), mark))
            }));
        }
        if facts.is_empty() {
            return;
        }
        // The live set is read again on return, whichever cells changed.
        self.ingested = None;
        let mut incoming = facts.iter().map(|(key, mark)| (*key, mark)).collect();
        self.replace_facts(&mut incoming, None, None, true);
        self.sealed.update(&mut incoming);
        if incoming.is_empty() {
            return;
        }
        let windows: BTreeSet<i64> = incoming.keys().map(|key| key.0).collect();
        self.grouped += windows.len() as u64;
        self.seal_all(dot_ms, true);
        let mut chunks: BTreeMap<i64, Vec<AggressionPrimitive>> = BTreeMap::new();
        for (key, mark) in incoming {
            let chunk = chunks.entry(chunk_of(key.0, dot_ms)).or_default();
            chunk.push(mark.clone());
        }
        let grouping = Grouping {
            view,
            sizing,
            bubbles,
            lane,
            opening_bursts,
        };
        for (chunk, facts) in chunks {
            let span = (chunk, chunk + bubble_chunk_ms(dot_ms));
            // The rest of a chunk drawn in part has its seams inside it.
            let drawn = (self.sealed.between(span.0, span.1 - 1))
                .any(|group| group.last_key().0 >= span.0 && group.first_key().0 < span.1);
            let seams = match (drawn, facts.first(), facts.last()) {
                (true, Some(first), Some(last)) => (
                    window_start(first.first_timestamp_ms, dot_ms),
                    window_start(last.first_timestamp_ms, dot_ms) + dot_ms,
                ),
                _ => span,
            };
            for group in grouping.cold(&facts, span) {
                self.sealed.insert(group, dot_ms);
            }
            self.join(seams.0, grouping);
            self.join(seams.1, grouping);
        }
        if (self.sealed).trim(around(view), MAX_SEALED_CELLS) {
            self.merged_through = None;
        }
    }

    /// Join the groups on either side of the seam at `seam_ms` that would
    /// obscure each other, whichever was drawn first.
    fn join(&mut self, seam_ms: i64, grouping: Grouping<'_>) {
        let view = grouping.view;
        let reach_ms = super::frontier_ms(view, grouping.bubbles.max_radius);
        let near = (
            seam_ms.saturating_sub(reach_ms),
            seam_ms.saturating_add(reach_ms),
        );
        let groups = self.sealed.take(near, |group| {
            group.last_key().0 >= near.0 && group.first_key().0 <= near.1
        });
        let (mut groups, after): (Vec<_>, Vec<_>) =
            (groups.into_iter()).partition(|group| group.first_key().0 < seam_ms);
        let before = groups.len();
        groups.extend(after);
        if (1..groups.len()).contains(&before) {
            let quantities = super::reference_quantities(&groups, grouping.opening_bursts);
            let reference = TapeReference {
                minimum_full: Decimal::ZERO,
                quantities: &quantities,
            };
            let Grouping {
                sizing,
                bubbles,
                lane,
                ..
            } = grouping;
            groups = merge_groups(groups, before, view, sizing, bubbles, lane, reference);
        }
        for group in groups {
            self.sealed.insert(group, view.dot_window_ms);
        }
    }
}

/// What a held tape's cells are grouped under.
#[derive(Clone, Copy)]
struct Grouping<'a> {
    view: TapeDotView,
    sizing: DotSizing,
    bubbles: &'a BubbleStyle,
    lane: &'a LiveLaneStyle,
    opening_bursts: &'a [i64],
}

impl Grouping<'_> {
    /// `facts` grouped by one causal pass over the chunk `[from_ms, until_ms)`,
    /// at the view's pixels a millisecond.
    fn cold(self, facts: &[AggressionPrimitive], (from_ms, until_ms): (i64, i64)) -> Vec<Group> {
        let (view, span_ms) = (self.view, until_ms - from_ms);
        let mut memory = TapeDotMemory::default();
        let _ = memory.project(
            facts,
            TapeDotView {
                now_ms: until_ms,
                window_ms: span_ms,
                geometry: TapeDotGeometry {
                    left_x: 0.0,
                    right_x: 1.0,
                    width_px: view.geometry.width_px * span_ms as f32 / view.window_ms as f32,
                    height_px: view.geometry.height_px,
                },
                ..view
            },
            self.sizing,
            self.bubbles,
            self.lane,
            self.opening_bursts,
        );
        let mut groups = memory.settled;
        groups.append(&mut memory.frontier);
        groups
    }
}

#[cfg(test)]
#[path = "sealed_tests.rs"]
mod tests;
