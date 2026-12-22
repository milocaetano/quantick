//! The candles' pane where the drawn frame has no columns: the slots on
//! screen it was not built over.
//!
//! The pane paints the last published frame at its own slots, so a pan, a
//! zoom or a worker behind the live edge leaves slots no cell can land in.
//! None of them is ever bare canvas, which a trader reads as an empty book:
//! past the frame's newest book, while that book is current, the book is
//! carried as it stands (a book is state that persists until it changes);
//! a recorded bar the worker has not projected yet shows the heat an earlier
//! frame drew for it, or its neighbour's book carried ([`KeptScreen`]);
//! and where no book exists — venue bars before capture, a gap open at the
//! edge, a book no longer current — the band says why.

use std::borrow::Cow;
use std::ops::Range;

use quantick_appearance::color::{PremultipliedRgba, with_opacity};
use quantick_appearance::scene::{Align, Quads, ScenePrim};
use quantick_orderflow::HeatmapCell;
use quantick_orderflow::config::theme::{OrderflowRenderStyle, Palette, heat_fill_parts};
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::kept_screen::{KeptScreen, Shows};
use quantick_orderflow::projection::{
    BEFORE_CAPTURE, BOOK_NOT_CURRENT, forward_book_preview, gap_label,
};

use super::heatmap::{DEPTH_CAPTION_OFFSET, GAP_DASH_PX, corners, palette_of, text_with_shadow};
use super::kept_bars::{hand_over, paint_bars};
use super::{dashed_vertical, layer, rgba, stroke};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;

/// How close to the newest instant, in normalized x, a cell must end to be
/// part of the newest book.
const NEWEST_EPSILON: f64 = 1e-6;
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
    /// Recorded bars the worker has not projected yet: the nearest bar's book
    /// carried, a light veil before any bar has one.
    Pending,
    /// Sealed bars the worker has not projected for this view, whose heat
    /// an earlier frame drew: that heat, kept ([`KeptScreen`]).
    Remembered,
    /// No book exists here; the label says why.
    NoBook(&'static str),
}

impl Uncovered {
    /// The words a band of this kind reads; none for a carried book, nor
    /// for bars still being computed: a caption there flashed with every
    /// rebuild, so the veil alone says it.
    #[must_use]
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::CarriedBook | Self::Remembered | Self::Pending => None,
            Self::NoBook(label) => Some(label),
        }
    }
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
/// Of the bars not projected yet, those `kept` holds are
/// [`Uncovered::Remembered`].
#[must_use]
pub fn uncovered_bands(
    layout: ProjectedLayout<'_>,
    frame: &VisibleOrderflow,
    kept: &KeptScreen,
) -> Vec<UncoveredBand> {
    let history = layout.history_rect();
    let Range { start: first, end } = framed_slots(frame);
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
    let newer_bars = match newest {
        Uncovered::NoBook(why) if why == gap_label(BOOK_NOT_CURRENT) => Uncovered::Pending,
        newest if frame.on_newest_bar => newest,
        _ => Uncovered::Pending,
    };
    let edge = |slot: usize| layout.slot_edge_x(slot);
    let mut stretches = vec![(
        f32::NEG_INFINITY,
        edge(prefix),
        Uncovered::NoBook(gap_label(BEFORE_CAPTURE)),
    )];
    for (slots, kind) in [
        (prefix..first, Uncovered::Pending),
        (end..newest_bar, newer_bars),
    ] {
        let (from, to) = (edge(slots.start), edge(slots.end));
        match kind {
            Uncovered::Pending => {
                let shown = layout.slots_within(slots, layout.history_rect());
                let mut runs = vec![(from, Uncovered::Pending)];
                for slot in shown {
                    let kind = match kept.shows(slot) {
                        Shows::Drawn(_) => Uncovered::Remembered,
                        Shows::Carried(_) | Shows::NotYetRead => Uncovered::Pending,
                    };
                    if runs.last().is_some_and(|(_, last)| *last != kind) {
                        runs.push((edge(slot), kind));
                    }
                }
                let ends = runs.iter().skip(1).map(|(left, _)| *left).chain([to]);
                let runs: Vec<_> = runs
                    .iter()
                    .zip(ends)
                    .map(|(&(l, k), r)| (l, r, k))
                    .collect();
                stretches.extend(runs);
            }
            _ => stretches.push((from, to, kind)),
        }
    }
    stretches.push((edge(newest_bar), f32::INFINITY, newest));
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

/// Over the frame's own heat: the price rows it was not built over, and the
/// heat it replaced as that fades out ([`hand_over`]). `None`
/// when the candles draw no depth or nothing is being replaced.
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
pub(super) fn framed_slots(frame: &VisibleOrderflow) -> Range<usize> {
    let lane = usize::from(frame.live_edge.is_some());
    frame.first_bar_index..frame.first_bar_index + frame.slot_count.saturating_sub(lane)
}

/// What the frame's newest book says past its edge: carried while it is
/// current, or the reason there is none — a gap still open at the edge, or a
/// book that stopped being current.
fn newest_book(frame: &VisibleOrderflow) -> Uncovered {
    let projection = &frame.projection;
    let edge = projection.live_now_x.unwrap_or(1.0);
    if let Some(gap) = projection
        .gaps
        .iter()
        .find(|gap| gap.lead_span.is_none() && gap.x1 >= edge - NEWEST_EPSILON)
    {
        return Uncovered::NoBook(gap_label(&gap.reason));
    }
    if !frame.current_book_live {
        return Uncovered::NoBook(gap_label(BOOK_NOT_CURRENT));
    }
    Uncovered::CarriedBook
}

/// The frame's newest book image: its exact current rows when it read them,
/// otherwise every row standing at the newest instant any cell reaches.
pub fn newest_book_cells(frame: &VisibleOrderflow) -> impl Iterator<Item = Cow<'_, HeatmapCell>> {
    let cells = &frame.projection;
    let current = cells.cells.iter().any(|cell| cell.current_book);
    let latest = cells
        .heat_cells()
        .filter(|cell| cell.lead_span.is_none())
        .map(|cell| cell.x1)
        .fold(f64::NEG_INFINITY, f64::max);
    cells.heat_cells().filter(move |cell| {
        if current {
            cell.current_book
        } else {
            cell.lead_span.is_none() && cell.x1 >= latest - NEWEST_EPSILON
        }
    })
}

/// The uncovered stretches as a layer of the depth pass: the carried book's
/// rows, and a filled, captioned band for every stretch with none. `None`
/// when the candles draw no depth or the frame covers the pane.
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
    let bands = uncovered_bands(layout, frame, screen);
    if bands.is_empty() {
        return None;
    }
    let style = style.sanitized();
    let palette = palette_of(&style);
    // The forward preview already paints the current book past the frame.
    let previewed = forward_book_preview(&style.live_lane, frame.current_book_live)
        && frame.projection.cells.iter().any(|cell| cell.current_book);
    let mut prims = vec![];
    let mut mesh = Quads::default();
    for band in &bands {
        let rect = band.rect;
        match band.kind {
            Uncovered::Remembered | Uncovered::Pending
                if paint_bars(
                    &mut mesh,
                    screen,
                    layout.slots_within(0..layout.total_bars, rect),
                    (layout, axis),
                    &style,
                ) => {}
            Uncovered::CarriedBook if previewed => {}
            Uncovered::CarriedBook => {
                for cell in newest_book_cells(frame) {
                    let Some((rgb, alpha)) =
                        heat_fill_parts(&style, cell.side, cell.intensity, cell.alpha)
                    else {
                        continue;
                    };
                    let row = layout.carried_rect(rect, &cell, style.min_cell_height);
                    if row.is_positive() {
                        let fill = rgba(rgb, alpha);
                        mesh.gradient_rect(corners(row), fill, fill);
                    }
                }
            }
            kind => {
                // Not computed yet is a light veil; no book at all, the gap's fill.
                let fill = match kind {
                    Uncovered::Pending => with_opacity(palette.muted_text, PENDING_VEIL_OPACITY),
                    _ => palette.gap_fill,
                };
                prims.push(ScenePrim::Rect(corners(rect), 0.0, fill.into()));
                let boundary = stroke(1.0, palette.gap_boundary);
                for x in [rect.left, rect.right] {
                    let inner = x > layout.chart_rect.left && x < layout.history_rect().right;
                    if inner {
                        dashed_vertical(
                            &mut prims,
                            x,
                            [rect.top, rect.bottom],
                            GAP_DASH_PX,
                            boundary,
                        );
                    }
                }
                if let Some(label) = kind.label().filter(|_| rect.width() >= CAPTION_MIN_PX) {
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
