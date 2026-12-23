//! Interpretation of displayed depth and coverage, independent of a painter.

use super::{BEFORE_CAPTURE, BOOK_BEYOND_LEAD, BOOK_NOT_CURRENT, BOOK_PENDING, HISTORY_EVICTED};
use crate::config::painting::GAP_EDGE_EPSILON;

/// Only an exactly confirmed row of the last known book can preview it in
/// chart forward space, on a pane whose lane asks for it (`previews`:
/// [`LiveLaneStyle::forward_book_preview`](crate::config::LiveLaneStyle::forward_book_preview)).
/// It is a snapshot preview, with no historical-time claim. A gapped book
/// supplies no eligible cells; a book with no update for a while is still
/// the last known book, and stays previewed.
pub fn current_book_preview(cell: &super::HeatmapCell, previews: bool) -> bool {
    previews && cell.current_book && !cell.time_averaged
}

/// The lane's depth caption: what its depth is, and what it leaves out. An
/// averaged lane cuts no reduction holes and no gaps around consumption
/// bubbles (the approved look), so it says so rather than hide them silently.
pub fn depth_caption(cells: &[super::HeatmapCell], preview_visible: bool) -> Option<&'static str> {
    let averaged = cells.iter().any(|cell| cell.time_averaged);
    let preview = preview_visible && cells.iter().any(|cell| current_book_preview(cell, true));
    match (averaged, preview) {
        (true, true) => Some(
            "Time-averaged depth · reduction holes not drawn\nCurrent book preview in forward space",
        ),
        (true, false) => Some("Time-averaged depth · reduction holes not drawn"),
        (false, true) => Some("Current book preview in forward space"),
        (false, false) => None,
    }
}

/// The age from which a drawn book says how old it is.
pub const BOOK_AGE_CAPTION_MS: i64 = 5_000;

/// What a pane says of a `book` that has had no update for a while at
/// `now_ms`, its clock: "Book 8 s old", then minutes, then hours; `None`
/// under [`BOOK_AGE_CAPTION_MS`] or without a book or a clock. It counts from
/// the book's own last stamp, never from a feed's status, so it is as true of
/// a feed that says nothing about its link as of a quiet market, and claims
/// nothing about either.
#[must_use]
pub fn book_age_caption(book: Option<super::BookSource>, now_ms: Option<i64>) -> Option<String> {
    let age_ms = now_ms?.checked_sub(book?.event_ms)?;
    let seconds = age_ms / 1_000;
    (age_ms >= BOOK_AGE_CAPTION_MS).then(|| {
        if seconds < 120 {
            format!("Book {seconds} s old")
        } else if seconds < 7_200 {
            format!("Book {} min old", seconds / 60)
        } else {
            format!("Book {} h old", seconds / 3_600)
        }
    })
}

/// Closed-bar membership of a normalized depth cell, excluding the live lane.
pub fn depth_cell_slots(x0: f64, x1: f64, regions: usize, has_lane: bool) -> (usize, usize, bool) {
    let regions = regions.max(1);
    let bars = regions.saturating_sub(usize::from(has_lane));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let first = (x0.clamp(0.0, 1.0) * regions as f64).floor() as usize;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let after = (x1.clamp(0.0, 1.0) * regions as f64).ceil() as usize;
    let touches_lane = has_lane && after > bars;
    if first >= bars {
        (bars, bars, touches_lane)
    } else {
        (first, after.max(first + 1).min(bars), touches_lane)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GapMarks {
    pub fill: bool,
    pub left_boundary: bool,
    pub right_boundary: bool,
}

/// Every absence is filled, so none reads as an empty book; a leading one
/// marks only its capture boundary, while interior gaps mark both. Viewport
/// edges are not coverage transitions.
pub fn gap_marks_bounds(
    left: f32,
    right: f32,
    chart_left: f32,
    chart_right: f32,
    leading: bool,
) -> GapMarks {
    let on_chart_edge = |x: f32| {
        (x - chart_left).abs() < GAP_EDGE_EPSILON || (x - chart_right).abs() < GAP_EDGE_EPSILON
    };
    GapMarks {
        fill: true,
        left_boundary: !leading && !on_chart_edge(left),
        right_boundary: !on_chart_edge(right),
    }
}

pub fn gap_label(reason: &str) -> &'static str {
    match reason {
        BEFORE_CAPTURE => "L2 unavailable before capture",
        BOOK_PENDING => "L2 loading for this stretch",
        HISTORY_EVICTED => "L2 history beyond retention",
        BOOK_BEYOND_LEAD => "L2 not read this far from the window",
        BOOK_NOT_CURRENT => "L2 not current · no book past NOW",
        "capture_disabled" => "L2 capture disabled",
        "sequence_gap" => "L2 sequence gap · resynchronizing",
        _ => "L2 continuity unavailable",
    }
}

#[cfg(test)]
#[path = "depth_display_tests.rs"]
mod caption_tests;
