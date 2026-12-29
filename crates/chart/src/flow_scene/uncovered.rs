//! The candles' pane where the drawn frame has no columns: the slots on
//! screen it was not built over.
//!
//! The pane paints the last published frame at its own slots, so a pan, a
//! zoom or a worker behind the live edge leaves slots no cell can land in.
//! None of them passes for an empty book:
//! past the frame's newest book, the book is carried as it stands (a book
//! is state that persists until it changes);
//! a recorded bar the worker has not projected yet shows the heat an earlier
//! frame drew for it, or its neighbour's book carried ([`KeptScreen`]);
//! where the book broke off, a gap open at the edge, the band says why;
//! and before the first book the pane keeps its own background, one line
//! standing where the book starts ([`BookStart`]).

use std::ops::Range;

use quantick_appearance::color::{PremultipliedRgba, with_opacity};
use quantick_appearance::scene::{Align, Quads, ScenePrim};
use quantick_orderflow::config::theme::{OrderflowRenderStyle, Palette, heat_fill_parts};
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::kept_screen::KeptScreen;
use quantick_orderflow::projection::{BEFORE_CAPTURE, HISTORY_EVICTED, MarketTransform, gap_label};

use super::heatmap::{
    DEPTH_CAPTION_OFFSET, GAP_DASH_PX, corners, fill_unread, palette_of, read_layout, start_line,
    text_with_shadow,
};
use super::kept_bars::{hand_over, paint_bars};
use super::{dashed_vertical, layer, rgba, stroke};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;

/// The narrowest band that carries its words; a narrower one keeps its fill.
const CAPTION_MIN_PX: f32 = 72.0;
/// The opacity, of 255, of the light veil over bars whose heat is not
/// computed yet: lighter than the canvas, so the stretch reads as loading,
/// never as an empty book, and far fainter than any heat.
const PENDING_VEIL_OPACITY: u8 = 22;
/// What reads over bars newer than a frame built on the newest bar.
pub(super) const PENDING_DEPTH_LABEL: &str = "depth catching up";
/// The fewest such bars that are marked: one is a bar that has just opened,
/// which the next published frame covers.
const PENDING_DEPTH_MIN_BARS: usize = 2;

/// What a stretch of the candles' pane outside the frame shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uncovered {
    /// The frame's newest book, carried as it stands: the book there is the
    /// book the frame last saw, which is still current.
    CarriedBook,
    /// Recorded bars the worker has not projected for this view yet: the heat
    /// an earlier frame drew for them, the nearest bar's book carried, a
    /// light veil before any bar has one, or no book where they ended before
    /// the one kept begins ([`KeptScreen`]).
    Pending,
    /// No book was recorded yet: the pane's own background.
    BeforeBook,
    /// No book exists here; the label says why.
    NoBook(&'static str),
}

/// What the pane keeps on screen, and the `(low, high)` price axis painted
/// now, which it is moved onto.
#[derive(Clone, Copy)]
pub struct KeptHeat<'a> {
    pub screen: &'a KeptScreen,
    pub axis: (f64, f64),
}

/// One stretch of the candles' pane outside the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UncoveredBand {
    pub rect: FlowRect,
    pub kind: Uncovered,
}

/// Every stretch of the candles' pane the frame has no slot for, left to
/// right: older than its first slot, newer than its last, and the forward
/// space past the newest bar. Empty when the frame covers the whole pane.
#[must_use]
pub fn uncovered_bands(
    layout: ProjectedLayout<'_>,
    frame: &VisibleOrderflow,
) -> Vec<UncoveredBand> {
    let history = layout.history_rect();
    let Range { start: first, end } = framed_slots(frame);
    // A frame of other bars stands past the last one, and none is its own.
    let end = if first < layout.total_bars {
        end
    } else {
        first
    };
    let newest_bar = layout.total_bars.max(end);
    let prefix = layout.prefix_len.min(first);
    // The newest book stands at the live edge when the frame was built on
    // the newest bar or reads a lane; otherwise it is a past slice's.
    let at_now = frame.on_newest_bar || frame.projection.live_now_x.is_some();
    let newest = if at_now {
        newest_book(frame)
    } else {
        Uncovered::Pending
    };
    // A book read as of an older frame says nothing about the bars since: a
    // pane shown again after a while owes them, it does not lack them.
    let newer_bars = if frame.on_newest_bar {
        newest
    } else {
        Uncovered::Pending
    };
    let edge = |slot: usize| layout.slot_edge_x(slot);
    let stretches = [
        (f32::NEG_INFINITY, edge(prefix), Uncovered::BeforeBook),
        (edge(prefix), edge(first), Uncovered::Pending),
        (edge(end), edge(newest_bar), newer_bars),
        (edge(newest_bar), f32::INFINITY, newest),
    ];
    stretches
        .into_iter()
        .filter_map(|(left, right, kind)| {
            let (left, right) = (left.max(history.left), right.min(history.right));
            (right > left).then_some(UncoveredBand {
                rect: FlowRect {
                    left,
                    right,
                    ..history
                },
                kind,
            })
        })
        .collect()
}

/// Over the frame's own heat: the book carried where a bar has none yet, and
/// the heat it replaced as that fades out ([`hand_over`]). `None` when the candles draw no depth or nothing is being replaced.
#[must_use]
pub(super) fn replaced_heat(
    layout: ProjectedLayout<'_>,
    frame: &VisibleOrderflow,
    style: &OrderflowRenderStyle,
    KeptHeat { screen, axis }: KeptHeat<'_>,
) -> Option<SceneLayer> {
    if !style.depth_layer {
        return None;
    }
    let history = layout.history_rect();
    let slots = (
        layout.slots_within(framed_slots(frame), history),
        layout.slots_within(layout.prefix_len..layout.total_bars, history),
    );
    let mut mesh = Quads::default();
    let on = (layout, axis);
    hand_over(&mut mesh, screen, slots, on, &style.sanitized());
    (!mesh.0.is_empty()).then(|| layer(history, vec![ScenePrim::Quads(mesh)]))
}

/// The bars on screen the frame has no slot for, older then newer.
pub(super) fn uncovered_slots(
    layout: ProjectedLayout<'_>,
    frame: &VisibleOrderflow,
) -> [Range<usize>; 2] {
    let framed = framed_slots(frame);
    let shown = |slots| layout.slots_within(slots, layout.history_rect());
    [
        shown(layout.prefix_len.min(framed.start)..framed.start),
        shown(framed.end..layout.total_bars.max(framed.end)),
    ]
}

/// The bars `frame` was built over, as global slots.
fn framed_slots(frame: &VisibleOrderflow) -> Range<usize> {
    frame.first_bar_index..frame.first_bar_index + frame.bar_slots()
}

/// What the frame's newest book says past its edge: carried, or the reason
/// there is none, a gap still open at the edge.
fn newest_book(frame: &VisibleOrderflow) -> Uncovered {
    match frame.gap_at_newest() {
        Some(gap) if gap.reason == BEFORE_CAPTURE => Uncovered::BeforeBook,
        Some(gap) => Uncovered::NoBook(gap_label(&gap.reason)),
        None => Uncovered::CarriedBook,
    }
}

/// Where the first book stands on the candles' pane, and since when.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BookStart {
    pub x: f32,
    pub from_ms: i64,
}

/// Where the recorded book began, once the front of it was evicted.
fn evicted_from(frame: &VisibleOrderflow) -> Option<i64> {
    (frame.recorded_from_ms).filter(|_| frame.recorded_from_ms != frame.book_from_ms)
}

/// What a book starting on a bar's very edge may fall short of it by.
const SLOT_EPSILON: f64 = 1e-6;

/// The start of the book on the candles' pane; `None` while it is off screen
/// or no book was recorded.
#[must_use]
pub fn book_start(layout: ProjectedLayout<'_>, frame: &VisibleOrderflow) -> Option<BookStart> {
    let from_ms = frame.recorded_from_ms?;
    let on = layout.on_frame(frame, None);
    let gaps = || {
        let gaps = frame.projection.gaps.iter().map(std::borrow::Cow::Borrowed);
        gaps.filter_map(|gap| on.transform.gap(gap))
    };
    // The front of the book is gone from these bars: they say so instead. A bar
    // that still holds its heat has no such gap and keeps its start.
    if gaps().any(|gap| gap.reason == HISTORY_EVICTED) {
        return None;
    }
    let before = gaps()
        .filter(|gap| gap.reason == BEFORE_CAPTURE && gap.lead_span.is_none())
        .map(|gap| gap.x1)
        .reduce(f64::max);
    let first = framed_slots(frame).start;
    let x = match before {
        // A frame that ends before the book does not show where it starts.
        // The bar it starts in shows its book over the bar's whole slot.
        Some(end) if end < 1.0 => {
            let slots = framed_slots(frame);
            let slot = slots.start + (end * frame.slot_count as f64 + SLOT_EPSILON) as usize;
            let slot = slot.min(slots.end.saturating_sub(1));
            // The recorded start is on an older bar: a cut inside a disconnect
            // drops that book and marks no gap for it.
            let open = frame.opens.get(slot - slots.start);
            if evicted_from(frame).is_some() && open.is_some_and(|open| *open > from_ms) {
                return None;
            }
            on.slot_edge_x(slot)
        }
        Some(_) => return None,
        // The book is as old as the first bar cut from trades, and only the
        // venue's own candles stand before it.
        None if first > 0 && first == layout.prefix_len && !gaps().any(|gap| gap.x0 <= 0.0) => {
            layout.slot_edge_x(first)
        }
        None => return None,
    };
    let pane = layout.history_rect();
    (x > pane.left && x < pane.right).then_some(BookStart { x, from_ms })
}

/// The one line at [`book_start`].
#[must_use]
pub(super) fn book_start_line(
    layout: ProjectedLayout<'_>,
    frame: &VisibleOrderflow,
    style: &OrderflowRenderStyle,
) -> Option<SceneLayer> {
    let start = (style.depth_layer && style.show_gaps).then(|| book_start(layout, frame))??;
    let pane = layout.history_rect();
    let line = start_line(start.x, pane, &palette_of(&style.sanitized()));
    Some(layer(pane, vec![line]))
}

/// The uncovered stretches as a layer of the depth pass: the carried book's
/// rows, a filled, captioned band where one broke off, and nothing before the
/// first. `None` when the candles draw no depth or the frame covers the pane.
#[must_use]
pub fn uncovered_depth(
    layout: ProjectedLayout<'_>,
    frame: &VisibleOrderflow,
    style: &OrderflowRenderStyle,
    KeptHeat { screen, axis }: KeptHeat<'_>,
) -> Option<SceneLayer> {
    if !style.depth_layer {
        return None;
    }
    let bands = uncovered_bands(layout, frame);
    if bands.is_empty() {
        return None;
    }
    let style = style.sanitized().painting(&frame.projection);
    let palette = palette_of(&style);
    // The forward preview already paints the current book past the frame.
    let previewed = style.live_lane.forward_book_preview
        && frame.projection.cells.iter().any(|cell| cell.current_book);
    let mut prims = vec![];
    let mut mesh = Quads::default();
    let onto = MarketTransform::IDENTITY.onto_axis(&frame.projection, axis);
    let rows = layout.with_transform(onto);
    for band in &bands {
        let rect = band.rect;
        match band.kind {
            Uncovered::Pending => {
                // Not computed yet is a light veil.
                let fill = with_opacity(palette.muted_text, PENDING_VEIL_OPACITY);
                let slots = layout.slots_within(0..layout.total_bars, rect);
                let bare = paint_bars(&mut mesh, screen, slots, (layout, axis), &style);
                for (stretch, coming) in bare {
                    let left = layout.slot_edge_x(stretch.start).max(rect.left);
                    let right = layout.slot_edge_x(stretch.end).min(rect.right);
                    let bare = FlowRect {
                        left,
                        right,
                        ..rect
                    };
                    if coming {
                        prims.push(ScenePrim::Rect(corners(bare), 0.0, fill.into()));
                    } else if let Some(from) = evicted_from(frame).filter(|_| style.show_gaps) {
                        // Bars that ended before the first book keep the background.
                        let gone = stretch.clone().find(|slot| !screen.ended_by(*slot, from));
                        if let Some(gone) = gone {
                            let left = layout.slot_edge_x(gone).max(rect.left);
                            let gone = FlowRect { left, ..bare };
                            no_book(&mut prims, gone, layout, &palette);
                        }
                    }
                }
            }
            Uncovered::BeforeBook => {}
            Uncovered::CarriedBook if previewed => {}
            Uncovered::CarriedBook => {
                for cell in frame.newest_book_cells() {
                    let Some((rgb, alpha)) =
                        heat_fill_parts(&style, cell.side, cell.intensity, cell.alpha)
                    else {
                        continue;
                    };
                    let row = rows.carried_rect(rect, &cell, style.min_cell_height);
                    if row.is_positive() {
                        let fill = rgba(rgb, alpha);
                        mesh.gradient_rect(corners(row), fill, fill);
                    }
                }
                let on = read_layout(rows);
                let booked = (frame.newest_book_cells()).map(|cell| {
                    let row = on.carried_rect(rect, &cell, style.min_cell_height);
                    (row, (cell.intensity, cell.alpha))
                });
                fill_unread(&mut mesh, rows, &style, booked);
            }
            Uncovered::NoBook(label) => {
                no_book(&mut prims, rect, layout, &palette);
                if rect.width() >= CAPTION_MIN_PX {
                    let at = [
                        rect.left + DEPTH_CAPTION_OFFSET[0],
                        rect.top + DEPTH_CAPTION_OFFSET[1],
                    ];
                    text_with_shadow(&mut prims, at, Align::TopLeft, label, palette.muted_text);
                }
            }
        }
    }
    if frame.on_newest_bar {
        mark_catching_up(&mut prims, layout, frame, &palette);
    }
    if !mesh.0.is_empty() {
        prims.insert(0, ScenePrim::Quads(mesh));
    }
    Some(layer(layout.history_rect(), prims))
}

/// `rect` as a stretch with no book: a fill, and a dashed boundary at each
/// side the pane does not end on.
fn no_book(
    prims: &mut Vec<ScenePrim>,
    rect: FlowRect,
    layout: ProjectedLayout<'_>,
    palette: &Palette<PremultipliedRgba>,
) {
    prims.push(ScenePrim::Rect(corners(rect), 0.0, palette.gap_fill.into()));
    let boundary = stroke(1.0, palette.gap_boundary);
    for x in [rect.left, rect.right] {
        if x > layout.chart_rect.left && x < layout.history_rect().right {
            dashed_vertical(prims, x, [rect.top, rect.bottom], GAP_DASH_PX, boundary);
        }
    }
}

/// A dashed edge where a frame built on the newest bar stops short of it, and
/// a caption: the book there is carried, not read yet.
fn mark_catching_up(
    prims: &mut Vec<ScenePrim>,
    layout: ProjectedLayout<'_>,
    frame: &VisibleOrderflow,
    palette: &Palette<PremultipliedRgba>,
) {
    let Some((band, _)) = (layout.uncovered_newest(framed_slots(frame).len()))
        .filter(|(_, missing)| *missing >= PENDING_DEPTH_MIN_BARS)
    else {
        return;
    };
    let edge = stroke(1.0, palette.gap_boundary);
    dashed_vertical(prims, band.left, [band.top, band.bottom], GAP_DASH_PX, edge);
    // Right-aligned on the band and clipped to the candles' pane, so a narrow
    // band still reads whole.
    let at = [
        band.right - DEPTH_CAPTION_OFFSET[0],
        band.top + DEPTH_CAPTION_OFFSET[1],
    ];
    text_with_shadow(
        prims,
        at,
        Align::TopRight,
        PENDING_DEPTH_LABEL,
        palette.muted_text,
    );
}
