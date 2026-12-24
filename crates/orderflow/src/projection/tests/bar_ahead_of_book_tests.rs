//! A bar the book has not reached the end of: its band is drawn once, and
//! neither the next update nor a lost book and its resync may change it.

use super::*;

const BAR_OPEN_MS: i64 = 10_000;
const BAR_CLOSE_MS: i64 = 10_800;
/// The next bar opens here, which ends the second bar's slot.
const NEXT_OPEN_MS: i64 = 11_000;

/// The first bar's whole book, then `steps` on level 100 inside the second.
fn history_with(steps: &[(i64, &str)]) -> (LiquidityHistory, u64) {
    let mut history = LiquidityHistory::new(config());
    history.install_snapshot(0, 1, snapshot(10)).unwrap();
    let mut update_id = 10;
    for (at_ms, quantity) in steps {
        update_id += 1;
        let delta = BookDelta::new(update_id, update_id, vec![level("100", quantity)], vec![]);
        history.apply_delta(*at_ms, &delta).unwrap();
    }
    (history, update_id)
}

/// Level 100's size on the second bar's slot, with the clock at `now_ms`.
fn second_bar_band(history: &LiquidityHistory, now_ms: i64) -> Option<Decimal> {
    let closed = [
        bar(0, BAR_OPEN_MS),
        bar(BAR_OPEN_MS, BAR_CLOSE_MS),
        bar(NEXT_OPEN_MS, NEXT_OPEN_MS + 200),
    ];
    let edge = crate::LiveEdge::new(now_ms, 5_000);
    let timeline = BarTimeline::from_bars(0, &closed, None, Some(edge));
    let regions = timeline.region_count() as f64;
    let prices = PriceWindow::new(dec("99.5"), dec("100.5")).unwrap();
    let projection = project(history, &timeline, prices);
    (projection.heat_cells())
        .find(|cell| cell.price_bucket == dec("100") && (cell.x0 * regions).round() == 1.0)
        .map(|cell| cell.quantity)
}

#[test]
fn a_bar_the_book_was_lost_in_keeps_its_band_through_the_resync() {
    let (mut history, _) = history_with(&[(10_100, "30"), (10_300, "30")]);
    history.mark_gap(10_300, "disconnected").unwrap();
    let lost = second_bar_band(&history, 11_500);
    history.install_snapshot(12_000, 2, snapshot(40)).unwrap();
    let back = second_bar_band(&history, 12_500);
    assert!(
        lost.is_some(),
        "the bar shows what was recorded before the loss"
    );
    assert_eq!(
        lost, back,
        "the resync recoloured a bar that closed during the loss"
    );
}

#[test]
fn a_closed_bar_keeps_its_band_when_the_next_update_lands() {
    // Thirty for 0.2 s, back to three: a touch, read by presence.
    let (mut history, update_id) = history_with(&[(10_100, "30"), (10_300, "3")]);
    let ahead = second_bar_band(&history, 11_500);
    let next = BookDelta::new(update_id + 1, update_id + 1, vec![], vec![]);
    history.apply_delta(11_400, &next).unwrap();
    let reached = second_bar_band(&history, 11_500);
    assert_eq!(
        ahead, reached,
        "an update that changed nothing recoloured the bar"
    );
    assert!(
        ahead.is_some_and(|size| size < dec("30")),
        "{ahead:?}: a touch is no wall"
    );
}

#[test]
fn a_level_still_open_stands_through_the_bar_the_book_has_not_finished() {
    // A wall from the bar's open; the book's last word is 0.3 s in, the bar
    // lasts a second. Cut at the last word it would read as a touch.
    let (history, _) = history_with(&[(BAR_OPEN_MS, "30"), (10_300, "30")]);
    assert_eq!(second_bar_band(&history, 11_500), Some(dec("30")));
}
