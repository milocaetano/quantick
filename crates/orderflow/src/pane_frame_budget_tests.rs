//! The pane's per-frame tape completion on the full-depth book costs what
//! its new prints cost, never what the published projection holds.
//!
//! On a live Cedro book (~1,430 levels, liquidity events on) every repaint
//! between two worker publications used to rebuild the whole pending
//! projection: the published tape carries depth evidence, so the overlay
//! was refused and every published cell, mark and liquidity event was
//! cloned and sorted again, idle or not. These tests repaint 120 frames over
//! one publication of the full-depth session and count the heap work of
//! [`PaneTape::complete_frame`] on the painting thread.
use super::*;
use crate::config::theme::OrderflowRenderStyle;
use crate::pane_tape::PaneTape;
use crate::projection::{
    AggressionPrimitive, DotSizing, TapeDotFrame, TapeDotGeometry, TapeDotMemory, TapeFacts,
    draws_bubble, project_tape_frame, project_tape_frame_with_overlay,
};
use quantick_engine::work_meter;

/// Repaints per run, at 60 frames a second.
const FRAMES: i64 = 120;
const FRAME_MS: i64 = 16;
/// A frame with no new print may allocate this much: the frame's own shell
/// and placement, whatever the published tape holds.
const IDLE_FRAME_BYTES: u64 = 64 * 1_024;
/// Prints the worker has not published when the repaints start: a worker
/// lagging its prints, as on the live book.
const PENDING_PRINTS: i64 = 400;
/// What one new print may add to its frame.
const BYTES_PER_NEW_PRINT: u64 = 4 * 1_024;

/// A print the worker has not published yet, `offset_ms` past the session.
fn unpublished(session: &Session, agg_id: u64, offset_ms: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: session.latest_ms + offset_ms,
        price: Decimal::from(MID + i64::try_from(agg_id % 4).unwrap() * TICK - TICK),
        quantity: Decimal::from(1 + i64::try_from(agg_id % 7).unwrap()),
        side: if agg_id.is_multiple_of(2) {
            Side::Buy
        } else {
            Side::Sell
        },
    }
}

/// What 120 repaints over one publication cost.
struct Repaints {
    /// Bytes each frame allocated, in order.
    bytes: Vec<u64>,
    /// New prints recorded before each frame.
    new_prints: Vec<u64>,
    /// Frames drawn as the published tape with the prints beside it.
    overlaid: usize,
    /// Native cells in the published tape.
    published_cells: usize,
}

/// Publish the session once, then repaint [`FRAMES`] frames with the worker
/// silent; every `print_every` frames (0: never) a new print arrives.
/// `paint` sees each frame drawn and its clock, after it is counted.
fn repaint(
    session: &mut Session,
    config: &HeatmapConfig,
    print_every: i64,
    pending_prints: i64,
    mut paint: impl FnMut(&VisibleOrderflow, i64),
) -> Repaints {
    let bars = session.bars.len();
    let ask = request(session, 0, bars, 1);
    let at_clock = session.clock(0);
    let published = session
        .engine
        .project_at(&ask, at_clock)
        .expect("the worker publishes");
    let facts = published
        .projection
        .tape_facts
        .as_deref()
        .expect("a native tape");
    assert!(facts.seal.is_some(), "the worker seals its tape");
    assert!(
        facts.clusters.iter().any(|cell| {
            cell.matched_quantity > Decimal::ZERO || !cell.liquidity_event_ids.is_empty()
        }),
        "the full-depth tape carries depth evidence"
    );
    let mut pane = PaneTape::default();
    let mut agg_id = session.agg_id + 10_000;
    for offset in 1..=pending_prints {
        pane.record(&unpublished(session, agg_id, offset), config);
        agg_id += 1;
    }
    let mut run = Repaints {
        bytes: Vec::new(),
        new_prints: Vec::new(),
        overlaid: 0,
        published_cells: facts.clusters.len(),
    };
    // The first frame folds the pending prints once.
    pane.complete_frame(config, &ask, Some(&published));
    for frame in 1..=FRAMES {
        let now_ms = session.latest_ms + pending_prints + frame * FRAME_MS;
        let new = u64::from(print_every > 0 && frame % print_every == 0);
        if new > 0 {
            pane.record(
                &unpublished(session, agg_id, now_ms - session.latest_ms),
                config,
            );
            agg_id += 1;
        }
        let mut at = ask.clone();
        at.lane_now_ms = Some(now_ms);
        let before = work_meter::tally();
        let drawn = pane
            .complete_frame(config, &at, Some(&published))
            .expect("the pane draws");
        run.bytes
            .push(work_meter::tally().since(before).alloc_bytes);
        run.new_prints.push(new);
        run.overlaid += usize::from(drawn.tape_overlay.is_some());
        paint(&drawn, now_ms);
    }
    run
}

#[test]
fn an_idle_frame_over_the_full_depth_tape_does_constant_work() {
    let mut session = session(3, false, 15_000);
    let idle = repaint(
        &mut session,
        &config(false, 15_000),
        0,
        PENDING_PRINTS,
        |_, _| {},
    );
    let lagging = repaint(
        &mut session,
        &config(false, 15_000),
        0,
        4 * PENDING_PRINTS,
        |_, _| {},
    );
    let worst = idle.bytes.iter().copied().max().unwrap();
    let total: u64 = idle.bytes.iter().sum();
    eprintln!(
        "PANE_FRAME idle published_cells={} overlaid={}/{FRAMES} worst_bytes={worst} mean_bytes={}",
        idle.published_cells,
        idle.overlaid,
        total / FRAMES as u64
    );
    assert_eq!(
        idle.overlaid, FRAMES as usize,
        "every frame keeps the published tape and carries its prints beside it"
    );
    assert!(
        worst <= IDLE_FRAME_BYTES,
        "an idle frame allocated {worst} bytes over {} published cells",
        idle.published_cells
    );
    assert_eq!(
        lagging.bytes.iter().max(),
        Some(&worst),
        "an idle frame copies none of the pending prints"
    );
}

#[test]
fn a_frame_with_new_prints_costs_what_its_prints_cost() {
    let mut session = session(3, false, 15_000);
    let busy = repaint(
        &mut session,
        &config(false, 15_000),
        4,
        PENDING_PRINTS,
        |_, _| {},
    );
    assert_eq!(busy.overlaid, FRAMES as usize, "no frame rebuilds the tape");
    for (frame, (bytes, new)) in busy.bytes.iter().zip(&busy.new_prints).enumerate() {
        assert!(
            *bytes <= IDLE_FRAME_BYTES + new * BYTES_PER_NEW_PRINT,
            "frame {frame} with {new} new prints allocated {bytes} bytes over {} published cells",
            busy.published_cells
        );
    }
}

/// The tape `frame` paints at `now_ms`: through the overlay beside the sealed
/// published cells into `sealed`, and through its complete projection with
/// no seal to trust into `complete`, as every pending frame used to be.
fn paint_both(
    frame: &VisibleOrderflow,
    config: &HeatmapConfig,
    now_ms: i64,
    (sealed, complete): (&mut TapeDotMemory, &mut TapeDotMemory),
) -> (TapeDotFrame, TapeDotFrame) {
    let mut style = OrderflowRenderStyle::from_config(config, [0, 0, 0, 255]);
    style.dot_sizing = Some(DotSizing {
        native_tape: true,
        tape_column_px: 2.0,
        candle_column_px: 12.0,
        px_per_price: 2.0,
        typed_full: None,
    });
    let mut edge = frame.live_edge.expect("the tape has a live edge");
    edge.now_ms = now_ms;
    let time = Some((edge, 100));
    let geometry = TapeDotGeometry {
        left_x: 1.0 - 1.0 / frame.slot_count.max(1) as f64,
        right_x: 1.0,
        width_px: 800.0,
        height_px: 600.0,
    };
    let prices = PriceWindow::new(Decimal::from(MID - 150), Decimal::from(MID + 150));
    let marks = |projection: &HeatmapProjection| -> Vec<AggressionPrimitive> {
        let drawn = projection.aggressions.iter();
        drawn
            .filter(|mark| draws_bubble(&style, mark))
            .cloned()
            .collect()
    };
    let overlaid = project_tape_frame_with_overlay(
        marks(&frame.projection),
        Some(sealed),
        &style,
        geometry,
        time,
        prices,
        frame.projection.tape_facts.as_deref(),
        frame.tape_overlay.as_deref(),
    )
    .expect("the overlay paints");
    let whole = frame.tape_projection();
    let unsealed = whole.tape_facts.as_deref().map(|facts| TapeFacts {
        seal: None,
        ..facts.clone()
    });
    let reference = project_tape_frame(
        marks(whole),
        Some(complete),
        &style,
        geometry,
        time,
        prices,
        unsealed.as_ref(),
    )
    .expect("the complete projection paints");
    (overlaid, reference)
}

/// Depth evidence once refused the overlay. It travels in the folded cells,
/// and the painter carves and rings from the tape frame drawn from them, so
/// the overlay paints the complete projection's tape, evidence included.
#[test]
fn the_overlay_paints_the_complete_tape_over_depth_evidence() {
    let config = config(false, 15_000);
    let mut session = session(3, false, 15_000);
    let (mut sealed, mut complete) = (TapeDotMemory::default(), TapeDotMemory::default());
    let mut linked = 0;
    repaint(&mut session, &config, 4, PENDING_PRINTS, |frame, now_ms| {
        let (overlaid, reference) =
            paint_both(frame, &config, now_ms, (&mut sealed, &mut complete));
        assert_eq!(overlaid.marks, reference.marks, "the tape at {now_ms}");
        assert_eq!(overlaid.max_radius, reference.max_radius, "at {now_ms}");
        assert_eq!(
            overlaid.full_quantity, reference.full_quantity,
            "at {now_ms}"
        );
        linked += overlaid
            .marks
            .iter()
            .filter(|mark| mark.matched_fraction > 0.0 || !mark.liquidity_event_ids.is_empty())
            .count();
    });
    assert!(linked > 0, "the painted tape carries depth evidence");
}
