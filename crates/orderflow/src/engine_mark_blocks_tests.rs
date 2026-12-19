//! Closed bars' bubbles and reductions on the full-depth book, with bubbles
//! on the candles: a marker and its evidence are the same whichever window
//! draws its bar ([`crate::projection::HeatBlocks`]).
use super::*;
use crate::{LiquidityEventPrimitive, LiquidityEvidence, SettledProjection};

/// The full-depth book with bubbles on the candles (a tape that is not
/// native, no volume dots), every reduction and every bubble drawn: the
/// safety cap and the budget fold, which a window decides, never bind.
fn bubble_session() -> Session {
    let mut config = config(false, 15_000);
    config.show_depth = true;
    config.live_lane.native_tape = false;
    config.volume_dots.enabled = false;
    config.max_visible_cells = 4_000_000;
    config.max_aggression_primitives = 1_000_000;
    let mut session = session_with(4, config);
    loop {
        let age = session.latest_ms - session.bars.last().expect("bars").open_time;
        if (10_000..50_000).contains(&age) {
            return session;
        }
        session.delta();
    }
}

/// The settled half `session` draws for bars `from..` up to the newest.
fn settled(session: &mut Session, from: usize) -> SettledProjection {
    let bars = session.bars.len();
    session
        .engine
        .project(&request(session, from, bars, 1), SettledAge::Due)
        .expect("a frame");
    let cache = session
        .engine
        .settled_cache
        .half
        .as_ref()
        .expect("a settled half");
    SettledProjection::clone(&cache.settled)
}

/// What a reduction marker shows, wherever it is drawn.
fn shown(event: &LiquidityEventPrimitive) -> (u64, i64, LiquidityEvidence, Decimal) {
    (
        event.event_id,
        event.timestamp_ms,
        event.evidence,
        event.matched_quantity,
    )
}

/// Each window starting at bar `from` is built by an engine that never drew
/// another, so nothing is cached: the left bar's reductions and bubbles,
/// those at its very edge included, are the ones the whole session's window
/// draws there, and so are their markers and evidence.
#[test]
fn a_reduction_marker_holds_through_pan_and_zoom() {
    let mut whole = bubble_session();
    let wide = settled(&mut whole, 0);
    let reach = whole.engine.config.liquidity_correlation_ms;
    let mut edge_aligned = 0;
    // Bar 3 holds the seam: the live half draws it.
    for from in 1..3 {
        let mut zoomed = bubble_session();
        let narrow = settled(&mut zoomed, from);
        let open = zoomed.bars[from].open_time;
        let in_view = |events: &[LiquidityEventPrimitive]| -> Vec<_> {
            events
                .iter()
                .filter(|event| event.timestamp_ms >= open)
                .map(shown)
                .collect()
        };
        let shown_narrow = in_view(&narrow.liquidity_events);
        assert!(!shown_narrow.is_empty(), "bars {from}..: reductions drawn");
        assert_eq!(
            in_view(&wide.liquidity_events),
            shown_narrow,
            "bars {from}..: the same markers, with the same evidence"
        );
        let marks = |marks: &[crate::AggressionPrimitive]| -> Vec<_> {
            let mut marks: Vec<_> = marks
                .iter()
                .filter(|mark| mark.first_timestamp_ms >= open)
                .map(|mark| (mark.agg_id, mark.quantity, mark.matched_quantity))
                .collect();
            marks.sort_unstable();
            marks
        };
        assert_eq!(
            marks(&wide.aggressions),
            marks(&narrow.aggressions),
            "bars {from}..: the same bubbles, matched alike"
        );
        edge_aligned += narrow
            .liquidity_events
            .iter()
            .filter(|event| {
                event.timestamp_ms >= open
                    && event.timestamp_ms < open + reach
                    && event.evidence == LiquidityEvidence::AggressionAligned
            })
            .count();
    }
    assert!(
        edge_aligned > 0,
        "some marker at a window's left edge is aligned with prints it may reach before it"
    );
}
