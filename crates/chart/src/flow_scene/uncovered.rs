//! The candles' pane where the drawn frame has no columns: the slots on
//! screen it was not built over.
//!
//! The pane paints the last published frame at its own slots, so a pan, a
//! zoom or a worker behind the live edge leaves slots no cell can land in.
//! None of them is ever bare canvas, which a trader reads as an empty book:
//! past the frame's newest book, while that book is current, the book is
//! carried as it stands (a book is state that persists until it changes);
//! recorded bars the worker has not projected yet read as loading; and where
//! no book exists — venue bars before capture, a gap open at the edge, a book
//! no longer current — the band says why.

use std::borrow::Cow;

use quantick_appearance::scene::{Align, Quads, ScenePrim};
use quantick_orderflow::HeatmapCell;
use quantick_orderflow::config::theme::{OrderflowRenderStyle, heat_fill_parts};
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::projection::{
    BEFORE_CAPTURE, BOOK_NOT_CURRENT, BOOK_PENDING, forward_book_preview, gap_label,
};

use super::heatmap::{DEPTH_CAPTION_OFFSET, GAP_DASH_PX, corners, palette_of, text_with_shadow};
use super::{dashed_vertical, layer, rgba, stroke};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;

/// How close to the newest instant, in normalized x, a cell must end to be
/// part of the newest book.
const NEWEST_EPSILON: f64 = 1e-6;
/// The narrowest band that carries its words; a narrower one keeps its fill.
const CAPTION_MIN_PX: f32 = 72.0;

/// What a stretch of the candles' pane outside the frame shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uncovered {
    /// The frame's newest book, carried as it stands: the book there is the
    /// book the frame last saw, which is still current.
    CarriedBook,
    /// Recorded bars the worker has not projected yet.
    Pending,
    /// No book exists here; the label says why.
    NoBook(&'static str),
}

impl Uncovered {
    /// The words a band of this kind reads; none for a carried book.
    #[must_use]
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::CarriedBook => None,
            Self::Pending => Some(gap_label(BOOK_PENDING)),
            Self::NoBook(label) => Some(label),
        }
    }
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
    let first = frame.first_bar_index;
    let bar_slots = frame
        .slot_count
        .saturating_sub(usize::from(frame.live_edge.is_some()));
    let end = first + bar_slots;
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
    let newer_bars = if frame.on_newest_bar {
        newest
    } else {
        Uncovered::Pending
    };
    let edge = |slot: usize| layout.slot_edge_x(slot);
    let stretches = [
        (
            f32::NEG_INFINITY,
            edge(prefix),
            Uncovered::NoBook(gap_label(BEFORE_CAPTURE)),
        ),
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
) -> Option<SceneLayer> {
    if !style.depth_layer {
        return None;
    }
    let bands = uncovered_bands(layout, frame);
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
                prims.push(ScenePrim::Rect(corners(rect), 0.0, palette.gap_fill.into()));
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
    if !mesh.0.is_empty() {
        prims.insert(0, ScenePrim::Quads(mesh));
    }
    Some(layer(layout.history_rect(), prims))
}
