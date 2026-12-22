//! What the candles' pane shows on every bar, kept from frame to frame so no
//! bar already drawn is ever cleared: it stays, moved with the view, until the
//! frame that replaces it, and the replaced picture fades out over the new one.
//!
//! Contract: the book worker answers late, so the frame on screen covers only
//! the bars it was built over. Each paint names, for every bar requested, one
//! picture of its heat: the newest frame kept that holds the bar, or, for a
//! bar no frame ever held, the book of the nearest bar one did, carried as
//! faintly as any carried band ([`CARRIED_BOOK_ALPHA`]): a placeholder for
//! recorded data on its way, never a claim about it. A bar is matched by its
//! open and the next bar's open, so a bar of another series never lends its
//! heat. When a bar's picture changes, the one before fades out over the new
//! one ([`HELD_CROSSFADE_FRAMES`]); the same bands on another frame change
//! nothing. Price rows a frame was not built over take its outermost row.
//! Another market clears everything ([`HeatBackdrop::clear`]); nothing else
//! does. Owner: the pane that sends requests and receives frames, which each
//! paint notes the bars requested ([`HeatBackdrop::note_bars`]), keeps the
//! frame it paints ([`HeatBackdrop::keep`]) and steps
//! ([`HeatBackdrop::advance`]).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use quantick_appearance::scene::Quads;
use quantick_orderflow::HeatmapCell;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::projection::{
    CARRIED_BOOK_ALPHA, HELD_CROSSFADE_FRAMES, HeatmapProjection, MarketTransform,
};

use super::heatmap::push_heat_cell;
use super::rgba;
use crate::flow_geometry::{FlowRect, ProjectedLayout};

/// The most frames kept. One is kept only for bars no other holds, so a pan
/// of overlapping frames keeps many screens.
pub const BACKDROP_FRAMES: usize = 24;

/// How near a bar's edge, in fractions of its slot, a band ends that stands
/// there.
const EDGE_EPSILON: f64 = 1e-6;
/// How far apart two places of one band in a bar may be, in fractions of its
/// slot, and still be the same place.
const SAME_PLACE: f64 = 1e-3;
/// How far apart two band strengths may be and still paint one colour.
const SAME_STRENGTH: f32 = 1.0 / 255.0;
/// Price windows a frame's outermost row is carried past its rows: any axis
/// a gesture reaches in one worker build.
const ROW_CARRY_WINDOWS: f64 = 1_000.0;

/// A frame kept, and where the last request puts its first bar.
#[derive(Clone)]
struct Kept {
    frame: Arc<VisibleOrderflow>,
    /// Global slot of the frame's first bar; `None` while none of its bars
    /// is requested.
    base: Option<i64>,
}

/// Which side of the bar carried a stretch stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Older,
    Newer,
}

/// One bar's heat as a frame held it.
#[derive(Clone)]
struct Picture {
    frame: Arc<VisibleOrderflow>,
    /// The bar held, counted from the frame's first.
    index: usize,
    /// Its tile in the frame; none for a bar not sealed yet.
    tile: Option<usize>,
    /// Set when the bar held stands in for a bar on that side of it.
    carry: Option<Side>,
}

/// The pictures one paint replaced, by bar ([`HeatBackdrop::bars`]), fading
/// out; `None` for a bar that had none.
struct Fade {
    old: BTreeMap<(i64, u32), Option<Picture>>,
    frames_left: u32,
}

/// The marks of a run of bars, as the frame kept for them drew them.
pub(super) struct KeptMarks {
    /// Only the run's bubbles, reductions and gaps.
    pub projection: HeatmapProjection,
    /// The frame's first bar and its regions, on the slots requested now.
    pub first_bar_index: usize,
    pub slot_count: usize,
    /// The run's bars.
    pub slots: Range<usize>,
}

impl KeptMarks {
    /// `layout` with the run's frame on the slots its bars have now, its rows
    /// moved onto `axis`, the price axis painted now.
    pub(super) fn layout<'a>(
        &self,
        layout: ProjectedLayout<'a>,
        axis: (f64, f64),
    ) -> ProjectedLayout<'a> {
        layout
            .bars_only(self.first_bar_index, self.slot_count)
            .with_transform(
                MarketTransform::IDENTITY.onto_axis_from(self.projection.price_window, axis),
            )
    }

    /// The run's bars on `layout`.
    pub(super) fn band(&self, layout: ProjectedLayout<'_>) -> FlowRect {
        let history = layout.history_rect();
        FlowRect {
            left: layout.slot_edge_x(self.slots.start).max(history.left),
            right: layout.slot_edge_x(self.slots.end).min(history.right),
            ..history
        }
    }
}

/// See the module docs.
#[derive(Default)]
pub struct HeatBackdrop {
    /// Frames kept, the newest first.
    frames: Vec<Kept>,
    /// Global slot of the first bar requested.
    first_slot: usize,
    /// Each requested bar's open, in slot order.
    opens: Vec<i64>,
    /// Each requested bar's picture as last advanced, in slot order.
    pictures: Vec<Option<Picture>>,
    /// Each bar in [`Self::pictures`] ([`Self::bars`]).
    pictured: Vec<(i64, u32)>,
    fades: Vec<Fade>,
    /// [`Self::stand_in`], cut once from the frame it names.
    stand_in: Option<(Arc<VisibleOrderflow>, Arc<VisibleOrderflow>)>,
}

/// How many of `frame`'s regions are bars.
fn bar_slots(frame: &VisibleOrderflow) -> usize {
    (frame.slot_count).saturating_sub(usize::from(frame.live_edge.is_some()))
}

/// The bar, counted from `frame`'s first, its tile `tile` is drawn in.
fn tile_index(frame: &VisibleOrderflow, tile: usize) -> usize {
    (frame.projection.tiles[tile].slot.0 * frame.slot_count as f64).round() as usize
}

impl Picture {
    /// The bar's bands, `x` in fractions of its slot.
    fn bands(&self) -> Cow<'_, [HeatmapCell]> {
        let projection = &self.frame.projection;
        if let Some(tile) = self.tile {
            return Cow::Borrowed(&projection.tiles[tile].cells);
        }
        let (count, index) = (self.frame.slot_count as f64, self.index as f64);
        let within = |x: f64| x * count - index;
        (projection.cells.iter())
            .filter(|cell| !cell.current_book && cell.lead_span.is_none())
            .filter_map(|cell| {
                let (x0, x1) = (within(cell.x0).max(0.0), within(cell.x1).min(1.0));
                (x1 > x0).then(|| HeatmapCell {
                    x0,
                    x1,
                    ..cell.clone()
                })
            })
            .collect::<Vec<_>>()
            .into()
    }

    /// Whether this frame's rows end short of `axis`, above and below.
    fn exposed(&self, axis: (f64, f64)) -> (bool, bool) {
        let onto = MarketTransform::IDENTITY.onto_axis_from(self.frame.projection.price_window, axis);
        (onto.y(0.0) > EDGE_EPSILON, onto.y(1.0) < 1.0 - EDGE_EPSILON)
    }

    fn is_exposed(&self, axis: (f64, f64)) -> bool {
        let (above, below) = self.exposed(axis);
        above || below
    }

    /// The outermost rows carried to where `axis` runs past the frame's.
    fn outer_rows(&self, axis: (f64, f64)) -> Vec<HeatmapCell> {
        let (above, below) = self.exposed(axis);
        if !above && !below {
            return Vec::new();
        }
        let bands = self.bands();
        let top = (bands.iter()).min_by(|a, b| a.y0.total_cmp(&b.y0));
        let bottom = (bands.iter()).max_by(|a, b| a.y1.total_cmp(&b.y1));
        let top = top.filter(|_| above).map(|cell| HeatmapCell {
            y0: -ROW_CARRY_WINDOWS,
            y1: cell.y0,
            ..cell.carried_over((0.0, 1.0))
        });
        let bottom = bottom.filter(|_| below).map(|cell| HeatmapCell {
            y0: cell.y1,
            y1: ROW_CARRY_WINDOWS,
            ..cell.carried_over((0.0, 1.0))
        });
        top.into_iter().chain(bottom).collect()
    }

    /// Whether `other` paints the bar's bands as this does, on the price rows
    /// both frames were built over.
    fn same_bands(&self, other: &Self) -> bool {
        let tile = |picture: &Self| {
            (picture.tile).map(|tile| Arc::clone(&picture.frame.projection.tiles[tile].cells))
        };
        if let (Some(a), Some(b)) = (tile(self), tile(other))
            && Arc::ptr_eq(&a, &b)
        {
            return true;
        }
        let windows = [self, other].map(|picture| picture.frame.projection.price_window);
        let shared = |cell: &&HeatmapCell| {
            (windows.iter().flatten())
                .all(|window| window.low < cell.price_bucket && cell.price_bucket < window.high)
        };
        let (mine, theirs) = (self.bands(), other.bands());
        (mine.iter().filter(shared)).eq_by_look(theirs.iter().filter(shared))
    }

    /// This picture onto `mesh`, over `slots` of `layout`: a bar's own, or
    /// the run it is carried over.
    fn paint(
        &self,
        mesh: &mut Quads,
        slots: Range<usize>,
        (layout, axis): (ProjectedLayout<'_>, (f64, f64)),
        style: &OrderflowRenderStyle,
    ) {
        let window = self.frame.projection.price_window;
        let run = layout
            .bars_only(slots.start, slots.len())
            .with_transform(MarketTransform::IDENTITY.onto_axis_from(window, axis));
        for cell in self.bands().iter() {
            let edge = match self.carry {
                None => {
                    push_heat_cell(mesh, cell, run, style, (false, false));
                    continue;
                }
                Some(Side::Newer) => cell.x1 >= 1.0 - EDGE_EPSILON,
                Some(Side::Older) => cell.x0 <= EDGE_EPSILON,
            };
            if edge {
                let carried = cell.carried_over((0.0, 1.0));
                push_heat_cell(mesh, &carried, run, style, (false, false));
            }
        }
        for row in self.outer_rows(axis) {
            push_heat_cell(mesh, &row, run, style, (false, false));
        }
    }
}

/// Two bars' bands compared by what they paint.
trait EqByLook {
    fn eq_by_look(self, other: Self) -> bool;
}

impl<'a, I: Iterator<Item = &'a HeatmapCell>> EqByLook for I {
    fn eq_by_look(mut self, mut other: Self) -> bool {
        loop {
            match (self.next(), other.next()) {
                (None, None) => return true,
                (Some(a), Some(b))
                    if a.side == b.side
                        && a.price_bucket == b.price_bucket
                        && (a.x0 - b.x0).abs() <= SAME_PLACE
                        && (a.x1 - b.x1).abs() <= SAME_PLACE
                        && (a.intensity - b.intensity).abs() <= SAME_STRENGTH
                        && (a.alpha - b.alpha).abs() <= SAME_STRENGTH => {}
                _ => return false,
            }
        }
    }
}

impl HeatBackdrop {
    /// The bars the pane requested: global slot `first_slot` opens at the
    /// first of `opens`, each next slot at the next.
    pub fn note_bars(&mut self, first_slot: usize, opens: impl IntoIterator<Item = i64>) {
        self.first_slot = first_slot;
        self.opens.clear();
        self.opens.extend(opens);
        for at in 0..self.frames.len() {
            self.frames[at].base = self.base_of(&self.frames[at].frame);
        }
    }

    /// Keep `frame`, the newest; one painted again is kept once. A frame
    /// every bar of which others hold goes once there are more than
    /// [`BACKDROP_FRAMES`], then the farthest from the bars requested.
    pub fn keep(&mut self, frame: &Arc<VisibleOrderflow>) {
        if (self.frames.first()).is_some_and(|kept| Arc::ptr_eq(&kept.frame, frame)) {
            return;
        }
        let kept = Kept {
            base: self.base_of(frame),
            frame: Arc::clone(frame),
        };
        let span = span_ms(frame);
        // A frame over the same bars or more replaces the older whole.
        (self.frames).retain(|older| {
            let older = span_ms(&older.frame);
            older.is_some_and(|older| {
                !span.is_some_and(|span| span.0 <= older.0 && older.1 <= span.1)
            })
        });
        self.frames.insert(0, kept);
        while self.frames.len() > BACKDROP_FRAMES {
            let gone = self.spare_frame();
            self.frames.remove(gone);
        }
    }

    /// The kept frame to forget: the oldest whose bars the others hold, else
    /// the one farthest from the bars requested. Never the newest.
    fn spare_frame(&self) -> usize {
        let span_at = |at: usize| span_ms(&self.frames[at].frame);
        let covered = |at: usize| {
            let Some((mut from, until)) = span_at(at) else {
                return true;
            };
            let mut others: Vec<_> = (0..self.frames.len())
                .filter(|&other| other != at)
                .filter_map(span_at)
                .collect();
            others.sort_unstable();
            for (start, end) in others {
                if start <= from {
                    from = from.max(end);
                }
            }
            from >= until
        };
        let middle = self.opens.get(self.opens.len() / 2).copied().unwrap_or(0);
        let far = |at: usize| {
            span_at(at).map_or(u64::MAX, |(from, until)| {
                middle.abs_diff(middle.clamp(from, until.max(from)))
            })
        };
        let older = 1..self.frames.len();
        (older.clone().rev().find(|&at| covered(at)))
            .or_else(|| older.max_by_key(|&at| far(at)))
            .unwrap_or(0)
    }

    /// Forget every frame kept and every picture: another market.
    pub fn clear(&mut self) {
        *self = Self {
            first_slot: self.first_slot,
            opens: std::mem::take(&mut self.opens),
            ..Self::default()
        };
    }

    /// The newest frame kept without its tape's prints, for a pane whose
    /// worker owes it a frame: the bars stay on screen while the tape starts
    /// over. `None` before the first.
    pub fn stand_in(&mut self) -> Option<Arc<VisibleOrderflow>> {
        let newest = &self.frames.first()?.frame;
        if let Some((of, cut)) = &self.stand_in
            && Arc::ptr_eq(of, newest)
        {
            return Some(Arc::clone(cut));
        }
        let mut projection = HeatmapProjection::clone(&newest.projection);
        projection.aggressions.retain(|mark| !mark.live);
        projection.tape_facts = None;
        projection.unbuilt_live_marks = None;
        let cut = Arc::new(VisibleOrderflow {
            projection: Arc::new(projection),
            tape_overlay: None,
            ..VisibleOrderflow::clone(newest)
        });
        self.stand_in = Some((Arc::clone(newest), Arc::clone(&cut)));
        Some(cut)
    }

    /// Open the next paint: name every requested bar's picture on `axis`, the
    /// `(low, high)` price axis painted now, and start fading out those that
    /// changed. Once per paint, after [`Self::note_bars`] and [`Self::keep`].
    pub fn advance(&mut self, axis: (f64, f64)) {
        for fade in &mut self.fades {
            fade.frames_left -= 1;
        }
        self.fades.retain(|fade| fade.frames_left > 0);
        let (next, bars) = (self.name_pictures(), self.bars());
        let before: BTreeMap<_, Option<Picture>> =
            (std::mem::take(&mut self.pictured).into_iter())
                .zip(std::mem::take(&mut self.pictures))
                .collect();
        let pairs = || {
            (bars.iter().zip(&next))
                .filter_map(|(bar, now)| Some((bar, before.get(bar)?, now.as_ref()?)))
        };
        // Other settings or rows change every sealed bar and the forming one
        // with them.
        let restyled = pairs().any(|(_, was, now)| {
            was.as_ref().is_some_and(|was| {
                was.carry.or(now.carry).is_none()
                    && was.tile.and(now.tile).is_some()
                    && !was.same_bands(now)
            })
        });
        let old: BTreeMap<_, _> = pairs()
            .filter(|(_, was, now)| {
                (was.as_ref()).is_none_or(|was| replaced(was, now, axis, restyled))
            })
            .map(|(bar, was, _)| (*bar, was.clone()))
            .collect();
        if !old.is_empty() {
            self.fades.push(Fade {
                old,
                frames_left: HELD_CROSSFADE_FRAMES,
            });
        }
        self.pictures = next;
        self.pictured = bars;
    }

    /// Whether a replaced picture still fades out, so the shell paints again.
    #[must_use]
    pub fn fading(&self) -> bool {
        !self.fades.is_empty()
    }

    /// Whether a kept frame holds the bar global slot `slot` draws.
    #[must_use]
    pub fn holds(&self, slot: usize) -> bool {
        self.held(slot).is_some()
    }

    /// The global slot of `frame`'s first bar, by a sealed bar both it and
    /// the last request name.
    fn base_of(&self, frame: &VisibleOrderflow) -> Option<i64> {
        let tiles = &frame.projection.tiles;
        let base = |slot: usize, tile: usize| {
            (self.first_slot + slot) as i64 - tile_index(frame, tile) as i64
        };
        // Tick bars can share an open, and only the last of them lasts any
        // time: that one names itself.
        let lasting = |&(_, (open, end)): &(usize, (i64, i64))| open < end;
        let sealed = tiles.iter().map(|tile| tile.bar_ms).enumerate().rev();
        if let Some((tile, (open, end))) = sealed.clone().find(lasting) {
            let at = self.opens.partition_point(|&other| other <= open);
            if self.opens.get(at) == Some(&end) && self.opens[at.saturating_sub(1)] == open {
                return Some(base(at - 1, tile));
            }
        }
        let asked = (self.opens.windows(2).map(|bar| (bar[0], bar[1]))).enumerate();
        let (at, bar) = asked.rev().find(lasting)?;
        let tile = (tiles.partition_point(|tile| tile.bar_ms.0 <= bar.0)).checked_sub(1)?;
        (tiles[tile].bar_ms == bar).then(|| base(at, tile))
    }

    /// Each requested bar's name from one request to the next: its open, and
    /// which of the bars sharing it this is.
    fn bars(&self) -> Vec<(i64, u32)> {
        let mut last = None;
        (self.opens.iter())
            .map(|&open| {
                let bar = match last {
                    Some((before, nth)) if before == open => (open, nth + 1),
                    _ => (open, 0),
                };
                last = Some(bar);
                bar
            })
            .collect()
    }

    /// The newest kept frame's picture of the bar `slot` draws: a sealed
    /// one's open and next open, as last requested, match its tile; the bars
    /// past the last tile of a frame that reached the newest bar have none.
    fn held(&self, slot: usize) -> Option<Picture> {
        let at = slot.checked_sub(self.first_slot)?;
        let bar = (*self.opens.get(at)?, self.opens.get(at + 1).copied());
        self.frames.iter().find_map(|Kept { frame, base }| {
            let index = usize::try_from(slot as i64 - (*base)?).ok()?;
            if index >= bar_slots(frame) {
                return None;
            }
            let tiles = &frame.projection.tiles;
            let middle = (index as f64 + 0.5) / frame.slot_count as f64;
            let tile = (tiles.partition_point(|tile| tile.slot.0 < middle).checked_sub(1))
                .filter(|&tile| tile_index(frame, tile) == index);
            let ours = match tile {
                Some(tile) => {
                    let (open, end) = tiles[tile].bar_ms;
                    (open, Some(end)) == bar
                }
                None => frame.on_newest_bar,
            };
            ours.then(|| Picture {
                frame: Arc::clone(frame),
                index,
                tile,
                carry: None,
            })
        })
    }

    /// Every requested bar's picture: a kept frame's, else the nearest bar's
    /// that has one, carried.
    fn name_pictures(&self) -> Vec<Option<Picture>> {
        let mut named: Vec<_> = (0..self.opens.len())
            .map(|at| self.held(self.first_slot + at))
            .collect();
        let held: Vec<usize> = (0..named.len()).filter(|&at| named[at].is_some()).collect();
        for at in 0..named.len() {
            if named[at].is_some() {
                continue;
            }
            let after = held.partition_point(|&held| held < at);
            let older = after.checked_sub(1).map(|before| (held[before], Side::Newer));
            let newer = held.get(after).map(|&held| (held, Side::Older));
            let nearest = (older.into_iter().chain(newer)).min_by_key(|(held, _)| at.abs_diff(*held));
            named[at] = nearest.and_then(|(from, side)| {
                Some(Picture {
                    carry: Some(side),
                    ..named[from].clone()?
                })
            });
        }
        named
    }

    fn picture(&self, slot: usize) -> Option<&Picture> {
        (self.pictures.get(slot.checked_sub(self.first_slot)?)).and_then(Option::as_ref)
    }

    /// The pictures of the bars in `slots` onto `mesh`, each on its bar's
    /// slot of `layout` and moved onto the axis painted now. Whether every
    /// one had a picture.
    pub(super) fn paint(
        &self,
        mesh: &mut Quads,
        slots: Range<usize>,
        on: (ProjectedLayout<'_>, (f64, f64)),
        style: &OrderflowRenderStyle,
    ) -> bool {
        let mut slot = slots.start;
        let mut whole = true;
        while slot < slots.end {
            let Some(picture) = self.picture(slot) else {
                whole = false;
                slot += 1;
                continue;
            };
            let from = slot;
            slot += 1;
            // One band over all the bars one bar is carried over.
            while slot < slots.end && picture.carry.is_some() && self.carries_on(picture, slot) {
                slot += 1;
            }
            picture.paint(mesh, from..slot, on, style);
        }
        whole
    }

    /// Whether `slot` shows the bar `picture` carries.
    fn carries_on(&self, picture: &Picture, slot: usize) -> bool {
        self.picture(slot).is_some_and(|next| {
            next.carry == picture.carry
                && next.index == picture.index
                && Arc::ptr_eq(&next.frame, &picture.frame)
        })
    }

    /// Over the frame's own heat on the bars in `slots`: the rows it was not
    /// built over, carried, then the pictures it replaced as they fade. Under
    /// each the canvas returns as far as the old picture is still there, so
    /// neither shows through the other brighter than it settles.
    pub(super) fn hand_over(
        &self,
        mesh: &mut Quads,
        (framed, shown): (Range<usize>, Range<usize>),
        (layout, axis): (ProjectedLayout<'_>, (f64, f64)),
        style: &OrderflowRenderStyle,
    ) {
        for slot in framed {
            let Some(picture) = self.picture(slot).filter(|picture| picture.is_exposed(axis))
            else {
                continue;
            };
            let window = picture.frame.projection.price_window;
            let bar = layout
                .bars_only(slot, 1)
                .with_transform(MarketTransform::IDENTITY.onto_axis_from(window, axis));
            for row in picture.outer_rows(axis) {
                push_heat_cell(mesh, &row, bar, style, (false, false));
            }
        }
        let [red, green, blue, _] = style.canvas_background;
        for fade in &self.fades {
            let weight = fade.frames_left as f32 / (HELD_CROSSFADE_FRAMES + 1) as f32;
            let veil = rgba([red, green, blue], weight);
            let faded = OrderflowRenderStyle {
                heat_opacity: style.heat_opacity * weight,
                ..style.clone()
            };
            for slot in shown.clone() {
                let bar = (slot.checked_sub(self.first_slot)).and_then(|at| self.pictured.get(at));
                let Some(old) = bar.and_then(|bar| fade.old.get(bar)) else {
                    continue;
                };
                let history = layout.history_rect();
                let left = layout.slot_edge_x(slot).max(history.left);
                let right = layout.slot_edge_x(slot + 1).min(history.right);
                mesh.gradient_rect([left, history.top, right, history.bottom], veil, veil);
                if let Some(old) = old {
                    old.paint(mesh, slot..slot + 1, (layout, axis), &faded);
                }
            }
        }
    }

    /// The marks earlier frames drew on the bars in `slots`, one entry per
    /// run of bars one frame holds.
    pub(super) fn marks(&self, slots: Range<usize>) -> Vec<KeptMarks> {
        let mut runs: Vec<(&Picture, Range<usize>)> = vec![];
        for slot in slots {
            let Some(picture) = self.picture(slot).filter(|picture| picture.carry.is_none())
            else {
                continue;
            };
            match runs.last_mut() {
                Some((first, run))
                    if run.end == slot
                        && Arc::ptr_eq(&first.frame, &picture.frame)
                        && first.index + run.len() == picture.index =>
                {
                    run.end += 1;
                }
                _ => runs.push((picture, slot..slot + 1)),
            }
        }
        (runs.into_iter())
            .filter_map(|(first, slots)| {
                let (from, count) = (&first.frame.projection, first.frame.slot_count);
                let edge = |bar: usize| bar as f64 / count as f64;
                let (x0, x1) = (edge(first.index), edge(first.index + slots.len()));
                let within = |x: f64| x0 <= x && x < x1;
                let mut projection = HeatmapProjection::empty(true, from.effective_grouping);
                projection.summarized = from.summarized;
                projection.volume_dots = from.volume_dots;
                projection.aggression_reference = from.aggression_reference;
                projection.summary_reference = from.summary_reference;
                projection.price_window = from.price_window;
                let bubbles = (from.aggressions.iter()).filter(|mark| !mark.live && within(mark.x));
                projection.aggressions = bubbles.cloned().collect();
                let events = (from.liquidity_events.iter()).filter(|event| within(event.x));
                projection.liquidity_events = events.cloned().collect::<Vec<_>>().into();
                let gaps = (from.gaps.iter())
                    .filter(|gap| gap.lead_span.is_none() && gap.x0 < x1 && gap.x1 > x0);
                projection.gaps = Arc::new(gaps.cloned().collect());
                Some(KeptMarks {
                    projection,
                    first_bar_index: slots.start.checked_sub(first.index)?,
                    slot_count: count,
                    slots,
                })
            })
            .collect()
    }
}

/// Whether `now` paints a bar otherwise than `was` did on `axis`.
/// `restyled` when this paint changed a sealed bar's own bands.
fn replaced(was: &Picture, now: &Picture, axis: (f64, f64), restyled: bool) -> bool {
    match (was.carry, now.carry) {
        (_, Some(_)) => false,
        // The bar that just opened, which the live book was carried onto.
        (Some(Side::Newer), None)
            if was.frame.on_newest_bar && now.tile.is_none() && !restyled =>
        {
            was.index + 1 != bar_slots(&was.frame)
        }
        (Some(_), None) => true,
        (None, None) if Arc::ptr_eq(&was.frame, &now.frame) => false,
        (None, None) => {
            let rows = was.is_exposed(axis) && !now.is_exposed(axis);
            // A bar still forming draws on; only a restyle replaces it.
            rows || match (was.tile, now.tile) {
                (None, None) => restyled,
                _ => !was.same_bands(now),
            }
        }
    }
}

/// The market time of the bars `frame` holds pictures of, `(from, until)`:
/// open-ended when it reached the newest bar. `None` for a frame with no
/// sealed bar, which names none of its bars.
fn span_ms(frame: &VisibleOrderflow) -> Option<(i64, i64)> {
    let tiles = &frame.projection.tiles;
    let (first, last) = (tiles.first()?, tiles.last()?);
    let until = if frame.on_newest_bar {
        i64::MAX
    } else {
        last.bar_ms.1
    };
    Some((first.bar_ms.0, until))
}

#[cfg(test)]
#[path = "backdrop_tests.rs"]
mod tests;
