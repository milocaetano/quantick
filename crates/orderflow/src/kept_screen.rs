//! What an order-flow pane keeps on screen: the one owner of it, and the
//! only way any of it goes.
//!
//! The rule: nothing drawn is cleared. It stays, moved with the view, until
//! what replaces it, and the old fades out as the new fades in. A late worker,
//! a pan, a zoom, a new bar, a setting or a tape started over is never a
//! reason to blank a bar; [`Cleared`] lists the only two there are.
//!
//! Contract: each paint calls [`KeptScreen::open_paint`] once and paints the
//! frame it answers; the painters ask it for every bar ([`KeptScreen::shows`]),
//! what that bar's picture replaced ([`KeptScreen::fading_at`]) and the marks
//! of the bars the frame lacks ([`KeptScreen::marks`]). A bar is matched by
//! its open and the next bar's open, so another series never lends its heat.
//! A bar no frame ever held shows the nearest one's book, as faint as any
//! carried band ([`CARRIED_BOOK_ALPHA`](crate::projection::CARRIED_BOOK_ALPHA)):
//! a placeholder for a read on its way, never a claim about the bar. Owner:
//! the pane that sends requests and receives frames.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use rust_decimal::Decimal;

use crate::HeatmapCell;
use crate::engine::VisibleOrderflow;
use crate::projection::{HELD_CROSSFADE_FRAMES, HeatmapProjection, MarketTransform, PriceWindow};

/// The most frames kept. One stays only for bars no other holds, so a pan
/// of overlapping frames keeps many screens.
pub const KEPT_FRAMES: usize = 24;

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
/// The share of a crossfade left past which a bar that changes again keeps
/// fading out the picture it was fading: most of what shows is still that one.
const STILL_THE_OLD: u32 = HELD_CROSSFADE_FRAMES / 2;

/// Why what a pane keeps goes. The list is closed on purpose: a setting, a
/// zoom, a seam or a late reply is no reason to clear, so none has a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cleared {
    /// Another market: nothing kept is about it, so it all goes at once.
    AnotherMarket,
    /// The recorded book itself was dropped (another capture bucket): no bar
    /// may show it again, and what is on screen fades into what is left.
    DataRemoved,
}

/// What one paint asks for.
#[derive(Debug)]
pub struct PaintAsk<I> {
    /// Global slot of the first bar requested.
    pub first_slot: usize,
    /// Each requested bar's open, in slot order.
    pub opens: I,
    /// The capture bucket the published book is recorded on: another one
    /// means the history before it was dropped ([`Cleared::DataRemoved`]).
    pub bucket: Decimal,
    /// The `(low, high)` price axis painted now.
    pub axis: (f64, f64),
}

/// What a pane shows on one bar.
#[derive(Clone, Copy)]
pub enum Shows<'a> {
    /// The bar's own heat, from the newest frame that held it.
    Drawn(&'a BarPicture),
    /// Never drawn: the nearest drawn bar's book, carried.
    Carried(&'a BarPicture),
    /// Never drawn, nor any bar near it: the first read is on its way.
    NotYetRead,
}

/// The picture a bar's own replaced, and the share of the change left to show.
#[derive(Clone, Copy)]
pub struct Replaced<'a> {
    /// `None` for a bar that had no picture.
    pub old: Option<&'a BarPicture>,
    /// In `(0, 1)`, falling by paint.
    pub weight: f32,
}

/// A frame kept, and where the last request puts its first bar.
#[derive(Clone)]
struct Kept {
    frame: Arc<VisibleOrderflow>,
    /// Global slot of the frame's first bar; `None` while none of its bars
    /// is requested.
    base: Option<i64>,
    /// The market time of its bars ([`span_ms`]).
    span: Option<Span>,
    /// One of its bars, `(index, (open, next open))`, as requested when it
    /// was kept: what names a frame of a market with no book, which has no
    /// sealed bar's heat to name it.
    anchor: Option<(usize, (i64, i64))>,
}

/// From the first bar's open to the last sealed one's end, and whether the
/// bars not sealed after it are held too.
type Span = (i64, (i64, bool));

/// Which side of the bar carried a stretch stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Older,
    Newer,
}

/// One bar's heat as a frame held it.
#[derive(Clone)]
pub struct BarPicture {
    frame: Arc<VisibleOrderflow>,
    /// The bar held, counted from the frame's first.
    index: usize,
    /// Its tile in the frame; none for a bar not sealed yet.
    tile: Option<usize>,
    /// Set when the bar held stands in for a bar on that side of it.
    carry: Option<Side>,
}

/// The marks of a run of bars, as the frame kept for them drew them.
pub struct KeptMarks {
    /// Only the run's bubbles, reductions and gaps.
    pub projection: HeatmapProjection,
    /// The frame's first bar and its regions, on the slots requested now.
    pub first_bar_index: usize,
    pub slot_count: usize,
    /// The run's bars.
    pub slots: Range<usize>,
}

/// A bar's name from one request to the next: its open, and which of the bars
/// sharing it this is.
type BarName = (i64, u32);

/// See the module docs.
#[derive(Default)]
pub struct KeptScreen {
    /// Frames kept, the newest first.
    frames: Vec<Kept>,
    first_slot: usize,
    opens: Vec<i64>,
    bucket: Option<Decimal>,
    /// The frames kept show a book since dropped: the next one replaces all.
    removed: bool,
    /// Each requested bar and its picture, in slot order.
    pictures: Vec<(BarName, Option<BarPicture>)>,
    /// Each bar whose picture was replaced: the one before, and the paints
    /// it still shows on.
    fades: BTreeMap<BarName, (Option<BarPicture>, u32)>,
    /// [`Self::stand_in`], cut once from the frame and the slot it names.
    stand_in: Option<(Arc<VisibleOrderflow>, usize, Arc<VisibleOrderflow>)>,
}

/// How many of `frame`'s regions are bars.
fn bar_slots(frame: &VisibleOrderflow) -> usize {
    (frame.slot_count).saturating_sub(usize::from(frame.live_edge.is_some()))
}

/// The bar, counted from `frame`'s first, its tile `tile` is drawn in.
fn tile_index(frame: &VisibleOrderflow, tile: usize) -> usize {
    (frame.projection.tiles[tile].slot.0 * frame.slot_count as f64).round() as usize
}

impl BarPicture {
    /// The bands to paint, `x` in fractions of the bar's slot, or of the
    /// stretch it is carried over.
    #[must_use]
    pub fn bands(&self) -> Cow<'_, [HeatmapCell]> {
        let Some(side) = self.carry else {
            return self.held_bands();
        };
        (self.held_bands().iter())
            .filter(|cell| match side {
                Side::Newer => cell.x1 >= 1.0 - EDGE_EPSILON,
                Side::Older => cell.x0 <= EDGE_EPSILON,
            })
            .map(|cell| cell.carried_over((0.0, 1.0)))
            .collect::<Vec<_>>()
            .into()
    }

    /// The price rows the bands' `y` were placed on.
    #[must_use]
    pub fn price_window(&self) -> Option<PriceWindow> {
        self.frame.projection.price_window
    }

    /// Whether `other` is the same bar's book carried on: one band serves both.
    #[must_use]
    pub fn carried_with(&self, other: &Self) -> bool {
        self.carry.is_some()
            && self.carry == other.carry
            && self.index == other.index
            && Arc::ptr_eq(&self.frame, &other.frame)
    }

    /// The bar's own bands, `x` in fractions of its slot.
    fn held_bands(&self) -> Cow<'_, [HeatmapCell]> {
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

    /// Whether `axis` runs past the rows this picture was built over.
    fn is_exposed(&self, axis: (f64, f64)) -> bool {
        let (above, below) = self.exposed(axis);
        above || below
    }

    /// The outermost rows carried to where `axis` runs past the frame's.
    #[must_use]
    pub fn outer_rows(&self, axis: (f64, f64)) -> Vec<HeatmapCell> {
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
        let (mine, theirs) = (self.held_bands(), other.held_bands());
        (mine.iter().filter(shared)).eq_by_look(theirs.iter().filter(shared))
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

impl KeptScreen {
    /// Open one paint: name every requested bar's picture, start fading out
    /// those that changed, and answer the frame to paint: `published`, or,
    /// while the worker owes one, the newest kept without its tape's prints.
    /// `None` before the first.
    pub fn open_paint(
        &mut self,
        ask: PaintAsk<impl IntoIterator<Item = i64>>,
        published: Option<&Arc<VisibleOrderflow>>,
    ) -> Option<Arc<VisibleOrderflow>> {
        if self.bucket.replace(ask.bucket).is_some_and(|last| last != ask.bucket) {
            self.clear(Cleared::DataRemoved);
        }
        self.note_bars(ask.first_slot, ask.opens);
        if let Some(frame) = published {
            self.keep(frame);
        }
        self.advance(ask.axis);
        published.cloned().or_else(|| self.stand_in())
    }

    /// The pane paints no flow layer: nothing is fading on it.
    pub fn hide(&mut self) {
        self.fades.clear();
        self.pictures.clear();
    }

    /// Forget what is kept, for one of the reasons there are.
    pub fn clear(&mut self, why: Cleared) {
        match why {
            Cleared::AnotherMarket => *self = Self::default(),
            Cleared::DataRemoved => {
                self.removed = true;
            }
        }
    }

    /// What the bar global slot `slot` draws shows.
    #[must_use]
    pub fn shows(&self, slot: usize) -> Shows<'_> {
        match self.pictured(slot) {
            Some((_, Some(picture))) if picture.carry.is_some() => Shows::Carried(picture),
            Some((_, Some(picture))) => Shows::Drawn(picture),
            _ => Shows::NotYetRead,
        }
    }

    /// The picture the bar `slot` draws still fades out, if it does.
    #[must_use]
    pub fn fading_at(&self, slot: usize) -> Option<Replaced<'_>> {
        let (old, left) = self.fades.get(&self.pictured(slot)?.0)?;
        Some(Replaced {
            old: old.as_ref(),
            weight: *left as f32 / (HELD_CROSSFADE_FRAMES + 1) as f32,
        })
    }

    /// Whether a replaced picture still fades out, so the shell paints again.
    #[must_use]
    pub fn fading(&self) -> bool {
        !self.fades.is_empty()
    }

    fn pictured(&self, slot: usize) -> Option<&(BarName, Option<BarPicture>)> {
        self.pictures.get(slot.checked_sub(self.first_slot)?)
    }

    fn note_bars(&mut self, first_slot: usize, opens: impl IntoIterator<Item = i64>) {
        self.first_slot = first_slot;
        self.opens.clear();
        self.opens.extend(opens);
        for at in 0..self.frames.len() {
            let Kept { frame, anchor, .. } = &self.frames[at];
            self.frames[at].base = self.base_of(frame, *anchor);
        }
    }

    /// Keep `frame`, the newest; one painted again is kept once. A frame over
    /// no bar the newer one lacks goes, then past [`KEPT_FRAMES`] one whose
    /// bars the others hold, else the farthest from the bars requested.
    fn keep(&mut self, frame: &Arc<VisibleOrderflow>) {
        if (self.frames.first()).is_some_and(|kept| Arc::ptr_eq(&kept.frame, frame)) {
            return;
        }
        if std::mem::take(&mut self.removed) {
            self.frames.clear();
        }
        let shared = self.bars_shared(frame);
        let anchor = shared.first().copied();
        let span = span_ms(frame).or_else(|| {
            let (first, last) = (shared.first()?, shared.last()?);
            Some((first.1.0, (last.1.1, frame.on_newest_bar)))
        });
        let kept = Kept {
            base: self.base_of(frame, anchor),
            frame: Arc::clone(frame),
            span,
            anchor,
        };
        self.frames.retain(|older| {
            older.span.is_some_and(|older| {
                !span.is_some_and(|span| span.0 <= older.0 && older.1 <= span.1)
            })
        });
        self.frames.insert(0, kept);
        while self.frames.len() > KEPT_FRAMES {
            let gone = self.spare_frame();
            self.frames.remove(gone);
        }
    }

    /// The kept frame to forget: the oldest whose bars the others hold, else
    /// the one farthest from the bars requested. Never the newest.
    fn spare_frame(&self) -> usize {
        let span_at = |at: usize| self.frames[at].span;
        let covered = |at: usize| {
            let Some((from, until)) = span_at(at) else {
                return true;
            };
            let mut reached = (from, false);
            let mut others: Vec<_> = (0..self.frames.len())
                .filter(|&other| other != at)
                .filter_map(span_at)
                .collect();
            others.sort_unstable();
            for (start, end) in others {
                if start <= reached.0 {
                    reached = reached.max(end);
                }
            }
            reached >= until
        };
        let middle = self.opens.get(self.opens.len() / 2).copied().unwrap_or(0);
        let far = |at: usize| {
            span_at(at).map_or(u64::MAX, |(from, until)| {
                middle.abs_diff(middle.clamp(from, until.0.max(from)))
            })
        };
        let older = 1..self.frames.len();
        (older.clone().rev().find(|&at| covered(at)))
            .or_else(|| older.max_by_key(|&at| far(at)))
            .unwrap_or(0)
    }

    /// The newest frame kept, on the slots its bars have now, without its
    /// tape's prints: the bars stay while the tape starts over. `None` when
    /// it names no bar requested.
    fn stand_in(&mut self) -> Option<Arc<VisibleOrderflow>> {
        let Kept { frame, base, .. } = self.frames.first()?;
        let first = usize::try_from((*base)?).ok()?;
        if let Some((of, at, cut)) = &self.stand_in
            && Arc::ptr_eq(of, frame)
            && *at == first
        {
            return Some(Arc::clone(cut));
        }
        let mut projection = HeatmapProjection::clone(&frame.projection);
        projection.aggressions.retain(|mark| !mark.live);
        projection.tape_facts = None;
        projection.unbuilt_live_marks = None;
        let cut = Arc::new(VisibleOrderflow {
            projection: Arc::new(projection),
            first_bar_index: first,
            tape_overlay: None,
            ..VisibleOrderflow::clone(frame)
        });
        self.stand_in = Some((Arc::clone(frame), first, Arc::clone(&cut)));
        Some(cut)
    }

    fn advance(&mut self, axis: (f64, f64)) {
        self.fades.retain(|_, (_, left)| {
            *left -= 1;
            *left > 0
        });
        let next: Vec<_> = self.bar_names().into_iter().zip(self.name_pictures()).collect();
        let before: BTreeMap<_, _> = std::mem::take(&mut self.pictures).into_iter().collect();
        let pairs = || {
            next.iter()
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
        for (bar, was, now) in pairs() {
            if !(was.as_ref()).is_none_or(|was| replaced(was, now, axis, restyled)) {
                continue;
            }
            let mid = self.fades.get(bar).is_some_and(|(_, left)| *left > STILL_THE_OLD);
            if !mid {
                let fade = (was.clone(), HELD_CROSSFADE_FRAMES);
                self.fades.insert(*bar, fade);
            }
        }
        self.pictures = next;
    }

    /// The global slot of `frame`'s first bar, by a sealed bar both it and
    /// the last request name, or by `anchor` when it has none.
    fn base_of(
        &self,
        frame: &VisibleOrderflow,
        anchor: Option<(usize, (i64, i64))>,
    ) -> Option<i64> {
        if frame.projection.tiles.is_empty() {
            let (index, (open, end)) = anchor?;
            let at = self.opens.partition_point(|&other| other <= open);
            let named = self.opens.get(at) == Some(&end) && at > 0 && self.opens[at - 1] == open;
            return named.then(|| (self.first_slot + at - 1) as i64 - index as i64);
        }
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

    /// The lasting bars of `frame` the last request names, each by its index
    /// in the frame, by their slots alone.
    fn bars_shared(&self, frame: &VisibleOrderflow) -> Vec<(usize, (i64, i64))> {
        let bars = (self.opens.windows(2)).zip(self.first_slot..);
        bars.filter_map(|(bar, slot)| {
            let index = slot.checked_sub(frame.first_bar_index)?;
            (index < bar_slots(frame) && bar[0] < bar[1]).then_some((index, (bar[0], bar[1])))
        })
        .collect()
    }

    fn bar_names(&self) -> Vec<BarName> {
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
    fn held(&self, slot: usize) -> Option<BarPicture> {
        let at = slot.checked_sub(self.first_slot)?;
        let bar = (*self.opens.get(at)?, self.opens.get(at + 1).copied());
        self.frames.iter().find_map(|Kept { frame, base, .. }| {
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
                None => frame.on_newest_bar || tiles.is_empty(),
            };
            ours.then(|| BarPicture {
                frame: Arc::clone(frame),
                index,
                tile,
                carry: None,
            })
        })
    }

    /// Every requested bar's picture: a kept frame's, else the nearest bar's
    /// that has one, carried.
    fn name_pictures(&self) -> Vec<Option<BarPicture>> {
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
                Some(BarPicture {
                    carry: Some(side),
                    ..named[from].clone()?
                })
            });
        }
        named
    }

    /// The marks earlier frames drew on the bars in `slots`, one entry per
    /// run of bars one frame holds.
    #[must_use]
    pub fn marks(&self, slots: Range<usize>) -> Vec<KeptMarks> {
        let mut runs: Vec<(&BarPicture, Range<usize>)> = vec![];
        for slot in slots {
            let Shows::Drawn(picture) = self.shows(slot) else {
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
fn replaced(was: &BarPicture, now: &BarPicture, axis: (f64, f64), restyled: bool) -> bool {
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

/// The market time of the bars `frame` holds pictures of: from its first
/// sealed bar's open to its last one's end and whether it holds the bars not
/// sealed after it. `None` for a frame with no sealed bar, which names none.
fn span_ms(frame: &VisibleOrderflow) -> Option<Span> {
    let tiles = &frame.projection.tiles;
    let (first, last) = (tiles.first()?, tiles.last()?);
    Some((first.bar_ms.0, (last.bar_ms.1, frame.on_newest_bar)))
}

#[cfg(test)]
#[path = "kept_screen_tests.rs"]
mod tests;
