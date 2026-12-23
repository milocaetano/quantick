use super::{BOOK_AGE_CAPTION_MS, book_age_caption, depth_caption};
use crate::projection::BookSource;
use crate::projection::HeatmapCell;

/// Review round 1 #7: an averaged lane draws no reduction holes and no
/// gaps around consumption bubbles (the approved look, as at 72a5a747);
/// its caption says so rather than hiding them silently.
#[test]
fn an_averaged_lane_says_its_reduction_holes_are_not_drawn() {
    let averaged = HeatmapCell {
        generation: 1,
        side: crate::RestingSide::Bid,
        price_bucket: rust_decimal::Decimal::from(99),
        quantity: rust_decimal::Decimal::from(5),
        x0: 0.5,
        x1: 0.9,
        y0: 0.2,
        y1: 0.3,
        intensity: 0.8,
        alpha: 0.8,
        carried: false,
        time_averaged: true,
        current_book: false,
        lead_span: None,
    };
    let caption = depth_caption(std::slice::from_ref(&averaged), false).unwrap();
    assert!(caption.contains("reduction holes not drawn"), "{caption}");
    let exact = HeatmapCell {
        time_averaged: false,
        ..averaged
    };
    assert_eq!(depth_caption(&[exact], false), None);
}

/// A feed that stops for good, trades and all, says nothing about its link:
/// the book's own stamp against the clock does. Nothing under five seconds,
/// then the age, counting on for as long as the clock runs.
#[test]
fn a_book_says_its_age_from_five_seconds_on() {
    let book = Some(BookSource {
        update_id: Some(7),
        event_ms: 1_000_000,
    });
    let said = |after_ms: i64| book_age_caption(book, Some(1_000_000 + after_ms));
    for quiet in [-300, 0, 600, 1_800, BOOK_AGE_CAPTION_MS - 1] {
        assert_eq!(said(quiet), None, "{quiet} ms");
    }
    assert_eq!(said(5_000).as_deref(), Some("Book 5 s old"));
    assert_eq!(said(8_999).as_deref(), Some("Book 8 s old"));
    assert_eq!(said(119_000).as_deref(), Some("Book 119 s old"));
    assert_eq!(said(120_000).as_deref(), Some("Book 2 min old"));
    assert_eq!(said(7_199_000).as_deref(), Some("Book 119 min old"));
    assert_eq!(said(3 * 3_600_000).as_deref(), Some("Book 3 h old"));
    // No clock or no book: nothing to say.
    assert_eq!(book_age_caption(book, None), None);
    assert_eq!(book_age_caption(None, Some(9_000_000)), None);
}
