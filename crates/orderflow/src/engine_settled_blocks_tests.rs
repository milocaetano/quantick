//! Closed bars' settled heat built once ([`crate::projection::HeatBlocks`])
//! on the full-depth book: a depth event in the open bar sweeps no closed
//! bar, the blocks assemble into exactly the half one sweep of the window
//! builds, and a block built as its bar seals equals one built late.
use super::*;
use crate::projection::{HeatBlockStats, HeatBlocks, project_settled_grouped};
use crate::{SettledProjection, VolumeDots};

/// The full-depth book with the candles' heat on as well as the tape's.
fn depth_session() -> Session {
    let mut config = config(false, 15_000);
    config.show_depth = true;
    session_with(4, config)
}

/// Record until the forming bar is 10 to 50 seconds old: every closed bar
/// is past its seal, and many events fit before the bar closes.
pub(super) fn inside_open_bar(session: &mut Session) {
    loop {
        let age = session.latest_ms - session.bars.last().expect("bars").open_time;
        if (10_000..50_000).contains(&age) {
            return;
        }
        session.delta();
    }
}

/// Project `request` on the session's engine, asking for fresh history, and
/// return the settled half it holds beside the same half built with no block
/// at all.
pub(super) fn settled_against_cold(
    session: &mut Session,
    request: &ProjectionRequest,
) -> (SettledProjection, SettledProjection) {
    settled_against(session, request, &mut HeatBlocks::default())
}

/// [`settled_against_cold`], the other half built with `blocks`.
pub(super) fn settled_against(
    session: &mut Session,
    request: &ProjectionRequest,
    blocks: &mut HeatBlocks,
) -> (SettledProjection, SettledProjection) {
    session
        .engine
        .project(request, SettledAge::Due)
        .expect("a frame");
    let engine = &session.engine;
    let cache = engine.settled_cache.half.as_ref().expect("a settled half");
    let rows = engine.settled_cache.rows.expect("price rows");
    let timeline = engine.timeline(request, engine.live_edge(request));
    let dots = request
        .dot_zoom
        .as_ref()
        .filter(|_| engine.config.volume_dots.enabled)
        .map(|zoom| VolumeDots::resolve(zoom, &request.closed, request.partial.as_ref()));
    let cold = project_settled_grouped(
        &engine.history,
        &timeline,
        rows.window().expect("price rows"),
        rows.grouping_span().expect("a grouping span"),
        dots.as_ref(),
        blocks,
    );
    (SettledProjection::clone(&cache.settled), cold)
}

#[test]
fn a_depth_event_in_the_open_bar_sweeps_no_closed_bar() {
    let mut session = depth_session();
    inside_open_bar(&mut session);
    let bars = session.bars.len();
    let newest = |session: &Session, revision| request(session, 0, bars, revision);
    session
        .engine
        .project(&newest(&session, 0), SettledAge::Due)
        .expect("a frame");
    assert!(
        session.engine.settled_cache.blocks.stats().blocks_built >= 3,
        "the first build keeps a block per sealed bar"
    );
    let (blocks, builds) = (
        session.engine.settled_cache.blocks.stats(),
        session.engine.projection_builds,
    );
    for event in 1..=60_i64 {
        session.delta();
        assert_eq!(
            session.bars.len(),
            bars,
            "event {event}: the bar stays open"
        );
        let revision = u64::try_from(event).unwrap();
        session
            .engine
            .project(&newest(&session, revision), SettledAge::Due)
            .expect("a frame");
    }
    assert_eq!(
        session.engine.projection_builds - builds,
        60,
        "every event rebuilds the settled half"
    );
    let work = session.engine.settled_cache.blocks.stats().since(blocks);
    assert_eq!(
        HeatBlockStats {
            runs_swept: 0,
            ..work
        },
        HeatBlockStats::default(),
        "no closed bar is swept or settled again and no block is rebuilt"
    );
}

#[test]
fn assembled_blocks_equal_one_sweep_of_the_window() {
    let mut session = depth_session();
    inside_open_bar(&mut session);
    let bars = session.bars.len();
    assert!(bars >= 4, "the fixture spans several bars");
    // A build before the windows, so the first window already reads blocks.
    session
        .engine
        .project(&request(&session, 0, bars, 0), SettledAge::Due)
        .expect("a frame");
    // Three windows with the tape, a slice panned back without it (a new
    // epoch: built cold), then that slice moved by a bar (read from blocks
    // and stitched).
    let windows = [
        (0, bars, true),
        (1, bars, true),
        (2, bars, true),
        (0, bars - 1, false),
        (1, bars - 1, true),
    ];
    for (step, (from, to, from_blocks)) in (1..).zip(windows) {
        session.delta();
        let before = session.engine.settled_cache.blocks.stats();
        let request = request(&session, from, to, u64::try_from(step).unwrap());
        let (assembled, cold) = settled_against_cold(&mut session, &request);
        assert!(!cold.cells.is_empty(), "bars {from}..{to}: heat is drawn");
        assert_eq!(assembled, cold, "bars {from}..{to}: assembled from blocks");
        let swept = session.engine.settled_cache.blocks.stats().since(before);
        if from_blocks {
            assert!(
                swept.closed_bars_swept <= 1,
                "bars {from}..{to}: read from blocks, swept {swept:?}"
            );
        }
    }
}

/// Tick bars can share an open: each keeps its own block, so the bars after
/// them are read from blocks, not swept again on every build.
#[test]
fn bars_sharing_an_open_are_read_from_their_blocks() {
    let mut session = depth_session();
    inside_open_bar(&mut session);
    let twin = session.bars[1].clone();
    session.bars.insert(1, twin);
    let bars = session.bars.len();
    let windows = [(bars, "with the tape"), (bars - 1, "without it")];
    for (step, (to, tape)) in (0..).step_by(2).zip(windows) {
        session.delta();
        let first = request(&session, 0, to, step);
        session
            .engine
            .project(&first, SettledAge::Due)
            .expect("a frame");
        session.delta();
        let before = session.engine.settled_cache.blocks.stats();
        let second = request(&session, 0, to, step + 1);
        let (assembled, cold) = settled_against_cold(&mut session, &second);
        assert_eq!(assembled, cold, "{tape}: assembled from blocks");
        let swept = session.engine.settled_cache.blocks.stats().since(before);
        assert!(
            swept.closed_bars_swept <= 2,
            "{tape}: {bars} bars, swept {swept:?}"
        );
    }
}

/// A bar that spanned two bars under another bar spec leaves no block
/// beside the bar's own once that spec is back.
#[test]
fn a_bar_spec_switched_back_keeps_one_block_per_bar() {
    let mut session = depth_session();
    inside_open_bar(&mut session);
    let bars = session.bars.clone();
    let open_ms = bars[0].open_time;
    let wider: Vec<Bar> = (bars.iter().enumerate())
        .filter(|(index, _)| *index != 1)
        .map(|(_, bar)| bar.clone())
        .collect();
    for (revision, spec) in [bars.clone(), wider, bars].into_iter().enumerate() {
        session.bars = spec;
        let ask = request(&session, 0, session.bars.len(), revision as u64);
        let (assembled, cold) = settled_against_cold(&mut session, &ask);
        assert_eq!(assembled, cold, "spec {revision}: assembled from blocks");
        assert_eq!(
            session.engine.settled_cache.blocks.blocks_at(open_ms),
            1,
            "spec {revision}: blocks at the first open"
        );
    }
}

/// A cap that keeps about three minutes of runs evicts behind the window
/// while far levels stand across kept blocks, and restarts them at its
/// cutoff: the blocks still assemble into what one sweep builds.
#[test]
fn blocks_follow_the_history_cap_eviction() {
    let mut config = config(false, 15_000);
    config.show_depth = true;
    config.max_history_runs = 20_000;
    let mut session = session_with(6, config);
    inside_open_bar(&mut session);
    let mut served = 0;
    for step in 1..=12_i64 {
        session.advance(5_000);
        let bars = session.bars.len();
        let before = session.engine.settled_cache.blocks.stats();
        let request = request(&session, 0, bars, u64::try_from(step).unwrap());
        let (assembled, cold) = settled_against_cold(&mut session, &request);
        assert_eq!(assembled, cold, "step {step}: assembled after eviction");
        let swept = session.engine.settled_cache.blocks.stats().since(before);
        served += usize::from(swept.closed_bars_swept + 2 < bars as u64);
    }
    assert!(
        session.engine.history.book_eviction().is_some(),
        "the cap evicted the front of the book"
    );
    assert!(served > 0, "some builds read blocks");
}

#[test]
fn a_block_built_at_its_seal_equals_one_built_late() {
    let mut session = depth_session();
    inside_open_bar(&mut session);
    let mut step = 0_i64;
    let mut project = |session: &mut Session| {
        step += 1;
        let bars = session.bars.len();
        let request = request(session, 0, bars, u64::try_from(step).unwrap());
        session
            .engine
            .project(&request, SettledAge::Due)
            .expect("a frame");
    };
    project(&mut session);
    // Live through the next bar close, building as the worker does, until
    // the bar that closed is sealed and kept, its heat and its reductions.
    let open = session.bars.last().expect("bars").open_time;
    let built = loop {
        for _ in 0..8 {
            session.delta();
        }
        project(&mut session);
        let blocks = &session.engine.settled_cache.blocks;
        if blocks.block(open).is_some() && blocks.mark_block(open).is_some() {
            break session.bars.len();
        }
        assert!(
            session.latest_ms - open < 2 * BAR_MS,
            "the closed bar is sealed within a bar"
        );
    };
    assert!(built > 1, "the bar closed before it was kept");

    let request = request(&session, 0, built, u64::try_from(step).unwrap());
    let engine = &session.engine;
    let rows = engine.settled_cache.rows.expect("price rows");
    let timeline = engine.timeline(&request, engine.live_edge(&request));
    let dots = request
        .dot_zoom
        .as_ref()
        .map(|zoom| VolumeDots::resolve(zoom, &request.closed, request.partial.as_ref()));
    let mut late = HeatBlocks::default();
    let _ = project_settled_grouped(
        &engine.history,
        &timeline,
        rows.window().expect("price rows"),
        rows.grouping_span().expect("a grouping span"),
        dots.as_ref(),
        &mut late,
    );
    let blocks = &engine.settled_cache.blocks;
    let at_seal = blocks.block(open).expect("kept at its seal");
    assert_eq!(Some(at_seal), late.block(open), "built late, heat equals");
    let marks = blocks.mark_block(open).expect("kept at its seal");
    assert_eq!(
        Some(marks),
        late.mark_block(open),
        "built late, marks equal"
    );
}

/// The settled step a depth event costs on the full-depth book once every
/// closed bar is kept: what the worker pays per publication.
#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn settled_step_per_depth_event_stays_within_budget() {
    /// Milliseconds the settled step may take on average.
    const SETTLED_STEP_MS: f64 = 8.0;
    let mut session = session(15, false, 15_000);
    inside_open_bar(&mut session);
    let bars = session.bars.len();
    session
        .engine
        .project(&request(&session, 0, bars, 0), SettledAge::Due)
        .expect("a frame");
    let mut total = 0.0;
    for event in 1..=60_i64 {
        session.delta();
        session.engine.project_timed(
            &request(&session, 0, bars, u64::try_from(event).unwrap()),
            SettledAge::Due,
            Instant::now,
        );
        total += f64::from(session.engine.stats.projection_ms);
    }
    let mean = total / 60.0;
    println!("settled_step_ms={mean:.2} over 60 depth events, {bars} bars");
    assert!(
        mean <= SETTLED_STEP_MS,
        "settled step {mean:.2} ms > {SETTLED_STEP_MS} ms"
    );
}
