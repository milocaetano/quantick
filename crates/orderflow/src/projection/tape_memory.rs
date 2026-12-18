//! Causal tape groups: the frontier may grow, settled memberships do not.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{self, AtomicBool};

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use super::dots::window_start;
use super::model::f64_span;
use super::tape::{TapeReference, position_tape_with};
use super::tape_group::{
    Group, NativeKey, PreviewDot, SettledReference, merge_groups, preview_groups,
};
use super::tiers::aggression_primitive;
use super::{
    AggressionPrimitive, DotSizing, PriceWindow, TapeDotGeometry, TapeFacts, TapeLineage,
    TapeOverlay, draws_bubble, normalized_area_size,
};
use crate::config::theme::OrderflowRenderStyle;
use crate::config::{BubbleStyle, LiveLaneStyle};
use crate::interaction::AggressionCluster;
use crate::scale::ReferenceLog;

#[cfg(test)]
#[path = "tests/dots_tests/tape_tests/native_fact_tests.rs"]
mod native_fact_tests;

#[path = "tape_past_memory.rs"]
mod past;

#[path = "tape_work.rs"]
mod work;
pub use work::TapeWork;

pub use past::PastTapeMemory;

/// Drawing inputs. Window, pixel geometry and price axis transform the
/// retained groups and never regroup them; only another native dot window
/// starts a new epoch. The pane decides which settings clear the memory
/// ([`HeatmapConfig::same_tape_grouping`](crate::HeatmapConfig::same_tape_grouping)).
#[derive(Debug, Clone, Copy)]
pub struct TapeDotView {
    pub now_ms: i64,
    pub window_ms: i64,
    pub dot_window_ms: i64,
    pub evicted_through_ms: Option<i64>,
    pub prices: PriceWindow,
    pub geometry: TapeDotGeometry,
}

/// The visible groups and one common area scale, at the configured radius
/// (discs may overlap).
pub struct TapeDotFrame {
    pub marks: Vec<AggressionPrimitive>,
    pub max_radius: f32,
    /// The exact grouping reference; drawing may use the stable tape's fixed
    /// one through [`DotSizing::draw`]. Under an automatic full size each
    /// tape mark's `size` is against the full in force when it began instead.
    pub full_quantity: Decimal,
}

/// Per-pane display history. Only newly closed native windows are merged;
/// each settled group retains its source facts until its whole centroid exits.
#[derive(Debug, Default, Clone)]
pub struct TapeDotMemory {
    epoch: Option<TapeDotView>,
    /// The longest window this epoch has drawn; groups are retained over it.
    retained_ms: i64,
    /// Once navigation transfers stable groups, distance from live cannot
    /// expire them before the bounded offscreen cache does.
    retained_bucket_ms: Option<i64>,
    retained_trim_at: Option<(i64, i64)>,
    settled: Vec<Group>,
    frontier: Vec<Group>,
    /// A frozen past has no forming window to pin at its right edge.
    frozen: bool,
    /// What the last sealed frame left reconciled; `None` rereads every cell.
    ingested: Option<Ingested>,
    reconciled: usize,
    merged_through: Option<i64>,
    /// Raised once the rebuild this memory reconciles in can no longer be
    /// adopted ([`crate::projection::TapeRebuild`]); the pass stops at the
    /// next window.
    abandoned: Option<Arc<AtomicBool>>,
    /// The automatic full size in force over time: a dot is sized against
    /// the one in force when it began, so a maximum that arrives or leaves
    /// the window never resizes a dot already drawn (#1869).
    drawn_full: ReferenceLog,
}

/// Every cell of `lineage` from `from_ms` and before `below_ms` has been
/// reconciled, under the same floor, bubble switches and eviction horizon.
#[derive(Debug, Clone)]
struct Ingested {
    lineage: Arc<TapeLineage>,
    /// The oldest window start read; a window grown past it reads older cells once.
    from_ms: i64,
    below_ms: i64,
    floor: Decimal,
    switches: (bool, bool, bool),
    horizon: Option<i64>,
    /// The overlay's keys: one that leaves the overlay rereads its published cell.
    overlay_keys: Vec<NativeKey>,
}

/// A sealed published tape, its accepted prints, and the drawing switches.
#[derive(Clone, Copy)]
pub struct TapeSource<'a> {
    pub facts: &'a TapeFacts,
    pub overlay: Option<&'a TapeOverlay>,
    pub style: &'a OrderflowRenderStyle,
}

impl TapeSource<'_> {
    /// The floor and bubble switches the cells are drawn under; a reconciled
    /// prefix is trusted only under the same ones.
    fn reading(self) -> (Decimal, (bool, bool, bool)) {
        let floor = self
            .overlay
            .map_or(self.facts.floor, |overlay| overlay.floor);
        let style = self.style;
        (
            floor,
            (style.lane_aggression_layer, style.show_buy, style.show_sell),
        )
    }
}

impl TapeDotMemory {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Once `abandoned` is raised, the rest of a pass is skipped and the
    /// memory is fit only to be dropped.
    pub fn abandon_when(&mut self, abandoned: Option<Arc<AtomicBool>>) {
        self.abandoned = abandoned;
    }

    fn is_abandoned(&self) -> bool {
        self.abandoned
            .as_ref()
            .is_some_and(|flag| flag.load(atomic::Ordering::Relaxed))
    }

    pub fn retained_group_count(&self) -> usize {
        self.settled.len() + self.frontier.len()
    }

    /// Native cells the last projection reconciled; for a sealed tape, only
    /// those after its seal plus the pending prints.
    pub fn reconciled_cells(&self) -> usize {
        self.reconciled
    }

    /// Includes a group's factual centroid even after one native constituent
    /// crossed the left edge, so the independent tape axis still contains it.
    pub fn price_range(&self, now_ms: i64, window_ms: i64) -> Option<(f64, f64)> {
        f64_span(
            self.settled
                .iter()
                .chain(&self.frontier)
                .filter(|group| group.visible_at(now_ms, window_ms))
                .filter_map(|group| group.mark.price.to_f64()),
        )
    }

    pub fn project(
        &mut self,
        marks: &[AggressionPrimitive],
        view: TapeDotView,
        sizing: DotSizing,
        bubbles: &BubbleStyle,
        lane: &LiveLaneStyle,
        opening_bursts: &[i64],
    ) -> TapeDotFrame {
        if !keys_native_cells(sizing, view) {
            return TapeDotFrame {
                marks: marks.to_vec(),
                max_radius: bubbles.max_radius,
                full_quantity: sizing.full_quantity(marks, true),
            };
        }
        self.prepare_epoch(view);
        // Marks carry no seal: the next sealed frame rereads every cell.
        self.ingested = None;
        let incoming = native_facts(marks, view);
        self.settle(
            incoming,
            None,
            marks,
            view,
            sizing,
            bubbles,
            lane,
            opening_bursts,
        )
    }

    /// Where the trusted reconciled prefix of `source`'s lineage ends at
    /// `view` (same lineage, floor and switches, horizon only moved on, window
    /// no earlier than what was read). `None` rereads it all.
    fn reconciled_below(&self, source: TapeSource<'_>, view: TapeDotView) -> Option<i64> {
        let seal = source.facts.seal.as_ref()?;
        let (floor, switches) = source.reading();
        self.ingested
            .as_ref()
            .filter(|state| {
                Arc::ptr_eq(&state.lineage, &seal.lineage)
                    && state.floor == floor
                    && state.switches == switches
                    && horizon_holds(state.horizon, view)
                    && view.now_ms.saturating_sub(view.window_ms) >= state.from_ms
            })
            .map(|state| state.below_ms)
    }

    /// [`Self::project`] for a sealed published tape and its accepted prints,
    /// reading only what can have changed since the same lineage's last frame;
    /// `marks` supply only the candle marks. `None` off native cells.
    #[allow(clippy::too_many_arguments)]
    pub fn project_sealed(
        &mut self,
        source: TapeSource<'_>,
        marks: &[AggressionPrimitive],
        view: TapeDotView,
        sizing: DotSizing,
        bubbles: &BubbleStyle,
        lane: &LiveLaneStyle,
        opening_bursts: &[i64],
    ) -> Option<TapeDotFrame> {
        let seal = source.facts.seal.as_ref()?;
        if !keys_native_cells(sizing, view) || seal.window_ms != view.dot_window_ms {
            return None;
        }
        self.prepare_epoch(view);
        let (floor, switches) = source.reading();
        let below = self.reconciled_below(source, view);
        let style = source.style;
        let window =
            |cell: &AggressionCluster| window_start(cell.first_timestamp_ms, view.dot_window_ms);
        let from = source.overlay.map(|overlay| overlay.from_ms);
        let drawn = |cell: &AggressionCluster| {
            let start = window(cell);
            cell.quantity > Decimal::ZERO
                && cell.quantity >= floor
                && from.is_none_or(|from| start >= from)
                && !view
                    .evicted_through_ms
                    .is_some_and(|horizon| start <= horizon)
                && start >= view.now_ms.saturating_sub(view.window_ms)
        };
        let key = |cell: &AggressionCluster| NativeKey(window(cell), cell.price_bucket);
        let cells = &source.facts.clusters;
        let first = below.map_or(0, |below| {
            cells.partition_point(|cell| window(cell) < below)
        });
        let overlay: &[AggressionCluster] = source.overlay.map_or(&[], |overlay| &overlay.cells);
        let mut overlay_keys: Vec<NativeKey> = overlay.iter().map(key).collect();
        overlay_keys.sort_unstable();
        // Keys that left the overlay reread their published cell: the
        // overlay's fold of it may differ from the worker's.
        let returning =
            self.ingested
                .as_ref()
                .filter(|_| below.is_some())
                .map_or(Vec::new(), |state| {
                    state
                        .overlay_keys
                        .iter()
                        .filter(|key| key.0 < below.unwrap_or(i64::MIN))
                        .filter(|key| overlay_keys.binary_search(key).is_err())
                        .filter_map(|key| {
                            let low = cells.partition_point(|cell| window(cell) < key.0);
                            cells[low..]
                                .iter()
                                .take_while(|cell| window(cell) == key.0)
                                .find(|cell| cell.price_bucket == key.1)
                        })
                        .collect()
                });
        // Later entries win: an overlay cell supersedes the published one
        // before either is filtered.
        let current: BTreeMap<NativeKey, &AggressionCluster> = returning
            .into_iter()
            .chain(&cells[first..])
            .chain(overlay)
            .map(|cell| (key(cell), cell))
            .collect();
        let owned: Vec<(NativeKey, AggressionPrimitive)> = current
            .into_iter()
            .filter(|(_, cell)| drawn(cell))
            .map(|(key, cell)| (key, aggression_primitive(cell.clone(), 0.0, 0.0, 0.0, true)))
            .filter(|(_, mark)| draws_bubble(style, mark))
            .collect();
        let incoming: BTreeMap<NativeKey, &AggressionPrimitive> =
            owned.iter().map(|(key, mark)| (*key, mark)).collect();
        let frame = self.settle(
            incoming,
            below,
            marks,
            view,
            sizing,
            bubbles,
            lane,
            opening_bursts,
        );
        let from_ms = match (below, self.ingested.as_ref()) {
            (Some(_), Some(state)) => state.from_ms,
            _ => view.now_ms.saturating_sub(view.window_ms),
        };
        self.ingested = Some(Ingested {
            lineage: Arc::clone(&seal.lineage),
            from_ms,
            below_ms: seal
                .through_ms
                .min(window_start(view.now_ms, view.dot_window_ms)),
            floor,
            switches,
            horizon: view.evicted_through_ms,
            overlay_keys,
        });
        Some(frame)
    }

    /// Reconcile `incoming` with the retained groups and draw the frame;
    /// cells before `below` are already current.
    #[allow(clippy::too_many_arguments)]
    fn settle(
        &mut self,
        mut incoming: BTreeMap<NativeKey, &AggressionPrimitive>,
        below: Option<i64>,
        marks: &[AggressionPrimitive],
        view: TapeDotView,
        sizing: DotSizing,
        bubbles: &BubbleStyle,
        lane: &LiveLaneStyle,
        opening_bursts: &[i64],
    ) -> TapeDotFrame {
        self.reconciled = incoming.len();
        let mut changed = self.replace_facts(
            &mut incoming,
            view.evicted_through_ms,
            below,
            lane.stable_size && sizing.typed_full.is_some(),
        );
        let mut windows: BTreeMap<i64, BTreeMap<NativeKey, AggressionPrimitive>> = BTreeMap::new();
        for (key, mark) in incoming {
            windows
                .entry(key.0)
                .or_default()
                .insert(key, normalized_native_fact(mark));
        }
        let mut forming = Vec::new();
        let mut settled_reference = SettledReference::default();
        let mut last_closed = None;
        for (window, sources) in windows {
            if self.is_abandoned() {
                return TapeDotFrame {
                    marks: Vec::new(),
                    max_radius: bubbles.max_radius,
                    full_quantity: Decimal::ONE,
                };
            }
            let groups = sources
                .into_iter()
                .map(|(key, mark)| Group::of(BTreeMap::from([(key, mark)])));
            let closed_at = window.saturating_add(view.dot_window_ms.max(1));
            if closed_at > view.now_ms {
                forming.extend(groups);
                continue;
            }
            // Settled groups a later window drops are let go once, after the last.
            self.seal_frontier_at(closed_at, view, bubbles.max_radius);
            last_closed = Some(closed_at);
            self.merged_through = Some(self.merged_through.map_or(window, |at| at.max(window)));
            let mut candidates = std::mem::take(&mut self.frontier);
            candidates.extend(groups);
            let quantities = reference_quantities(&candidates, opening_bursts);
            let minimum_full = settled_reference.minimum_full(
                &self.settled,
                &candidates,
                sizing,
                (closed_at, view.window_ms),
                opening_bursts,
            );
            // In force from the window's start, so its own dots read it. Logged
            // per closed window, never per frame: a dot's size depends on the
            // prints alone, not on which frames were drawn.
            if sizing.typed_full.is_none() {
                let groups = self.settled.iter().chain(&candidates);
                let full = in_view_full(groups, view, closed_at, opening_bursts);
                self.drawn_full.observe(window, full);
            }
            let reference = TapeReference {
                minimum_full,
                quantities: &quantities,
            };
            self.frontier = merge_groups(candidates, view, sizing, bubbles, lane, reference);
            changed = true;
        }
        if let Some(closed_at) = last_closed {
            let reach = self.retained_ms.max(view.window_ms).saturating_mul(2);
            self.drawn_full.prune(closed_at.saturating_sub(reach));
        }
        if let Some(closed_at) = last_closed
            && self.retained_bucket_ms.is_none()
        {
            let retained_ms = self.retained_ms;
            self.settled
                .retain(|group| group.retained_at(closed_at, retained_ms));
        }
        if changed {
            self.coalesce_coincident();
        }
        self.seal_at(view.now_ms, view, bubbles.max_radius);
        self.trim_history(view, changed);
        let has_forming = !forming.is_empty();
        let active: Vec<&Group> = self.frontier.iter().chain(&forming).collect();
        let quantities = reference_quantities(active.iter().copied(), opening_bursts);
        let reference = TapeReference {
            minimum_full: self.reference(
                &active,
                sizing,
                view.now_ms,
                view.window_ms,
                opening_bursts,
            ),
            quantities: &quantities,
        };
        let active = preview_groups(
            &active,
            view,
            sizing,
            bubbles,
            lane,
            reference,
            has_forming.then_some(view.now_ms),
            opening_bursts,
        );
        // The same reference policy sizes frontier merges and final discs;
        // factual quantities and moments still include the burst.
        let reference_quantities = (!opening_bursts.is_empty() && sizing.typed_full.is_none())
            .then(|| {
                self.settled
                    .iter()
                    .map(|group| group.reference_quantity(opening_bursts))
                    .chain(active.iter().map(|dot| dot.reference_quantity))
                    .collect::<Vec<_>>()
            });
        let shown: Vec<_> = self
            .settled
            .iter()
            .filter(|group| {
                !(lane.stable_size && sizing.typed_full.is_some())
                    || group.visible_at(view.now_ms, view.window_ms)
            })
            .map(|group| group.mark.clone())
            .chain(active.into_iter().map(|dot: PreviewDot| dot.mark))
            .collect();
        self.draw(shown, reference_quantities, marks, view, sizing, bubbles)
    }

    /// Place and size `shown`, and pass the candle marks of `marks` through.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        mut shown: Vec<AggressionPrimitive>,
        reference_quantities: Option<Vec<Decimal>>,
        marks: &[AggressionPrimitive],
        view: TapeDotView,
        sizing: DotSizing,
        bubbles: &BubbleStyle,
    ) -> TapeDotFrame {
        position_tape_with(
            &mut shown,
            view.now_ms,
            view.window_ms,
            view.geometry.left_x,
            (!self.frozen).then_some(view.dot_window_ms),
        );
        for mark in &mut shown {
            mark.y = view.prices.y_unclamped(mark.price).unwrap_or(mark.y);
        }
        let adjusted_full = reference_quantities.and_then(|quantities| {
            shown
                .iter()
                .zip(quantities)
                .filter(|(mark, _)| view.geometry.visible(mark))
                .map(|(_, quantity)| quantity)
                .max()
                .filter(|quantity| *quantity > Decimal::ZERO)
        });
        shown.retain(|mark| mark.x >= view.geometry.left_x && mark.x <= view.geometry.right_x);
        shown.sort_by(|a, b| {
            a.quantity
                .cmp(&b.quantity)
                .then(a.first_timestamp_ms.cmp(&b.first_timestamp_ms))
                .then(a.agg_id.cmp(&b.agg_id))
        });
        let full = adjusted_full.unwrap_or_else(|| {
            sizing.full_quantity(
                shown.iter().filter(|mark| view.geometry.visible(mark)),
                true,
            )
        });
        for mark in &mut shown {
            let in_force = if sizing.typed_full.is_none() {
                self.drawn_full.at(mark.first_timestamp_ms).unwrap_or(full)
            } else {
                full
            };
            mark.size = normalized_area_size(mark.quantity, in_force);
        }
        shown.extend(marks.iter().filter(|mark| !mark.live).cloned());
        TapeDotFrame {
            marks: shown,
            max_radius: bubbles.max_radius,
            full_quantity: full,
        }
    }

    /// Whether `view` begins a new display epoch: only another native dot
    /// window, which keys the cells differently.
    fn starts_over(&self, view: TapeDotView) -> bool {
        self.epoch
            .is_some_and(|old| old.dot_window_ms != view.dot_window_ms)
    }

    fn prepare_epoch(&mut self, view: TapeDotView) {
        if self.starts_over(view) {
            self.clear();
        }
        self.epoch = Some(view);
        self.retained_ms = self.retained_ms.max(view.window_ms);
    }

    fn replace_facts(
        &mut self,
        incoming: &mut BTreeMap<NativeKey, &AggressionPrimitive>,
        evicted: Option<i64>,
        below: Option<i64>,
        keep_newer: bool,
    ) -> bool {
        // A worker publication may predate facts the pane already drew;
        // cells only grow, except by the explicit eviction below.
        let replaces = |held: &AggressionPrimitive, next: &AggressionPrimitive| {
            (!keep_newer
                || (next.trade_count >= held.trade_count
                    && next.quantity >= held.quantity
                    && next.buy_quantity >= held.buy_quantity
                    && next.quantity - next.buy_quantity >= held.quantity - held.buy_quantity))
                && !same_native_fact(held, next)
        };
        // Cells before `below` arrive only from the overlay or as keys that
        // left it; a group wholly before it is visited for those keys alone.
        let early: Vec<NativeKey> = below.map_or_else(Vec::new, |below| {
            incoming
                .range(..NativeKey(below, Decimal::MIN))
                .map(|(key, _)| *key)
                .collect()
        });
        let mut any_changed = false;
        for group in self.settled.iter_mut().chain(&mut self.frontier) {
            let before = group.sources.len();
            if let Some(horizon) = evicted
                && group
                    .sources
                    .first_key_value()
                    .is_some_and(|(key, _)| key.0 <= horizon)
            {
                group.sources.retain(|key, _| key.0 > horizon);
            }
            let mut changed = before != group.sources.len();
            let reaches = below.is_none_or(|below| {
                group
                    .sources
                    .last_key_value()
                    .is_some_and(|(key, _)| key.0 >= below)
            });
            if reaches {
                for (key, source) in &mut group.sources {
                    if let Some(next) = incoming.remove(key)
                        && replaces(source, next)
                    {
                        *source = normalized_native_fact(next);
                        changed = true;
                    }
                }
            } else {
                for key in &early {
                    if let Some(source) = group.sources.get_mut(key)
                        && let Some(next) = incoming.remove(key)
                        && replaces(source, next)
                    {
                        *source = normalized_native_fact(next);
                        changed = true;
                    }
                }
            }
            if changed {
                group.refresh();
                any_changed = true;
            }
        }
        self.settled.retain(|group| !group.sources.is_empty());
        self.frontier.retain(|group| !group.sources.is_empty());
        any_changed
    }

    fn coalesce_coincident(&mut self) {
        let mut candidates: BTreeMap<(Decimal, Decimal), Vec<usize>> = BTreeMap::new();
        let mut groups: Vec<(bool, Group)> = Vec::new();
        let retained = std::mem::take(&mut self.settled)
            .into_iter()
            .map(|group| (true, group))
            .chain(
                std::mem::take(&mut self.frontier)
                    .into_iter()
                    .map(|group| (false, group)),
            );
        for (sealed, group) in retained {
            let key = (group.mean_ms(), group.mark.price);
            let indices = candidates.entry(key).or_default();
            if let Some(index) = indices
                .iter()
                .copied()
                .find(|index| groups[*index].1.coincides(&group))
            {
                let (was_sealed, existing) = &mut groups[index];
                *was_sealed |= sealed;
                existing.sources.extend(group.sources);
                existing.refresh();
            } else {
                indices.push(groups.len());
                groups.push((sealed, group));
            }
        }
        for (sealed, group) in groups {
            if sealed {
                self.settled.push(group);
            } else {
                self.frontier.push(group);
            }
        }
    }

    fn seal_at(&mut self, now_ms: i64, view: TapeDotView, radius: f32) {
        self.seal_frontier_at(now_ms, view, radius);
        if self.retained_bucket_ms.is_none() {
            let retained_ms = self.retained_ms;
            self.settled
                .retain(|group| group.retained_at(now_ms, retained_ms));
        }
    }

    /// Settle the frontier groups no dot at `now_ms` can reach any more, and
    /// let go of the frontier groups `now_ms` no longer keeps.
    fn seal_frontier_at(&mut self, now_ms: i64, view: TapeDotView, radius: f32) {
        let frontier_ms = (2.0 * f64::from(radius) * view.window_ms as f64
            / f64::from(view.geometry.width_px.max(f32::MIN_POSITIVE)))
        .ceil()
        .min(view.window_ms as f64) as i64;
        let cutoff = now_ms.saturating_sub(frontier_ms.max(view.dot_window_ms));
        for group in std::mem::take(&mut self.frontier) {
            if group.mark.last_timestamp_ms <= cutoff {
                self.settled.push(group);
            } else {
                self.frontier.push(group);
            }
        }
        if self.retained_bucket_ms.is_none() {
            let retained_ms = self.retained_ms.max(view.window_ms);
            self.frontier
                .retain(|group| group.retained_at(now_ms, retained_ms));
        }
    }

    fn reference(
        &self,
        active: &[&Group],
        sizing: DotSizing,
        now_ms: i64,
        window_ms: i64,
        opening_bursts: &[i64],
    ) -> Decimal {
        if sizing.typed_full.is_some() {
            return Decimal::ZERO;
        }
        let (eligible, factual) = self
            .settled
            .iter()
            .chain(active.iter().copied())
            .filter(|group| group.visible_at(now_ms, window_ms))
            .map(|group| {
                (
                    if opening_bursts.is_empty() {
                        group.mark.quantity
                    } else {
                        group.reference_quantity(opening_bursts)
                    },
                    group.mark.quantity,
                )
            })
            .fold(
                (Decimal::ZERO, Decimal::ZERO),
                |(eligible, factual), (next, quantity)| (eligible.max(next), factual.max(quantity)),
            );
        if eligible > Decimal::ZERO {
            eligible
        } else {
            factual
        }
    }
}

/// The automatic full size in force once a window closes at `closed_at`:
/// the largest reference-eligible quantity in view, in time and on the price
/// axis, else the largest factual one; zero when nothing is in view.
fn in_view_full<'a>(
    groups: impl Iterator<Item = &'a Group>,
    view: TapeDotView,
    closed_at: i64,
    opening_bursts: &[i64],
) -> Decimal {
    let (eligible, factual) = groups
        .filter(|group| group.visible_at(closed_at, view.window_ms))
        .filter(|group| (view.prices.low..=view.prices.high).contains(&group.mark.price))
        .fold(
            (Decimal::ZERO, Decimal::ZERO),
            |(eligible, factual), group| {
                (
                    eligible.max(group.reference_quantity(opening_bursts)),
                    factual.max(group.mark.quantity),
                )
            },
        );
    if eligible > Decimal::ZERO {
        eligible
    } else {
        factual
    }
}

fn keys_native_cells(sizing: DotSizing, view: TapeDotView) -> bool {
    sizing.native_tape && view.geometry.valid() && view.window_ms > 0
}

/// Whether the reconciled cells survive `view`'s eviction horizon: it only
/// moved forward, or the cells it would give back have already expired.
fn horizon_holds(reconciled: Option<i64>, view: TapeDotView) -> bool {
    match (reconciled, view.evicted_through_ms) {
        (None, _) => true,
        (Some(old), Some(new)) if new >= old => true,
        (Some(old), _) => old < view.now_ms.saturating_sub(view.window_ms),
    }
}

fn reference_quantities<'a>(
    groups: impl IntoIterator<Item = &'a Group>,
    opening_bursts: &[i64],
) -> Vec<Decimal> {
    if opening_bursts.is_empty() {
        Vec::new()
    } else {
        groups
            .into_iter()
            .map(|group| group.reference_quantity(opening_bursts))
            .collect()
    }
}

fn native_facts(
    marks: &[AggressionPrimitive],
    view: TapeDotView,
) -> BTreeMap<NativeKey, &AggressionPrimitive> {
    marks
        .iter()
        .filter(|mark| mark.live && mark.quantity > Decimal::ZERO)
        .filter_map(|mark| {
            let window = window_start(mark.first_timestamp_ms, view.dot_window_ms);
            if view
                .evicted_through_ms
                .is_some_and(|horizon| window <= horizon)
            {
                return None;
            }
            if window < view.now_ms.saturating_sub(view.window_ms) {
                return None;
            }
            Some((NativeKey(window, mark.price_bucket), mark))
        })
        .collect()
}

fn normalized_native_fact(mark: &AggressionPrimitive) -> AggressionPrimitive {
    let mut source = mark.clone();
    source.x = 0.0;
    source.y = 0.0;
    source.size = 0.0;
    source
}

/// Compare retained facts on every factual field, ignoring projection ink.
/// The exhaustive pattern makes a new primitive field require a decision.
fn same_native_fact(left: &AggressionPrimitive, right: &AggressionPrimitive) -> bool {
    let AggressionPrimitive {
        agg_id,
        agg_ids,
        generation,
        side,
        consumed_side,
        quantity,
        buy_share,
        live,
        price_bucket,
        price_span,
        price,
        trade_count,
        first_timestamp_ms,
        last_timestamp_ms,
        timestamp_quantity,
        matched_quantity,
        buy_quantity,
        matched_fraction,
        liquidity_event_ids,
        folded_marks,
        x: _,
        y: _,
        size: _,
    } = left;
    *agg_id == right.agg_id
        && agg_ids == &right.agg_ids
        && *generation == right.generation
        && *side == right.side
        && *consumed_side == right.consumed_side
        && *quantity == right.quantity
        && *buy_share == right.buy_share
        && *live == right.live
        && *price_bucket == right.price_bucket
        && *price_span == right.price_span
        && *price == right.price
        && *trade_count == right.trade_count
        && *first_timestamp_ms == right.first_timestamp_ms
        && *last_timestamp_ms == right.last_timestamp_ms
        && *timestamp_quantity == right.timestamp_quantity
        && *matched_quantity == right.matched_quantity
        && *buy_quantity == right.buy_quantity
        && *matched_fraction == right.matched_fraction
        && liquidity_event_ids == &right.liquidity_event_ids
        && *folded_marks == right.folded_marks
}
