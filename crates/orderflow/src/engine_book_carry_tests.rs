//! The live book on a short tape, frame by frame: drawn from its last update
//! out to the lane's live edge however slow the book is, the carried stretch
//! labelled as such, the book's age said beside it, and never carried across
//! a gap.
use super::*;
use crate::projection::{HeatmapCell, book_age_caption};
use quantick_engine::{Side, Trade};
use quantick_orderbook::{BookCoverage, BookDelta, BookSnapshot};
use std::time::Duration;

const WINDOW_MS: i64 = 300;
const GENERATION: u64 = 1;
const FRAME_MS: i64 = 16;
const CONFIRM_MS: i64 = 50;
const EPSILON: f64 = 1e-9;
/// The one print: the tape is quiet after it, as on the trader's frame.
const PRINT_MS: i64 = 1_000;
/// The market time one chunk of the recorded book spans (`chunk_tiles`).
const CHUNK_MS: i64 = 30_000;

fn config() -> HeatmapConfig {
    HeatmapConfig {
        show_depth: false,
        show_aggressions: true,
        live_lane: crate::LiveLaneStyle {
            enabled: true,
            show_depth: true,
            show_aggressions: true,
            native_tape: true,
            window: crate::LaneWindow::Fixed { ms: WINDOW_MS },
            ..Default::default()
        },
        // The native tape is a tape of volume dots: only it runs on the
        // supplied clock.
        volume_dots: crate::config::VolumeDotStyle {
            enabled: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn print() -> Trade {
    Trade {
        agg_id: 1,
        timestamp_ms: PRINT_MS,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// A bid wall at 95 and an ask wall at 108, then one print.
fn engine() -> BookEngine {
    engine_with(config())
}

fn engine_with(config: HeatmapConfig) -> BookEngine {
    let mut engine = BookEngine::new("WINV26");
    engine.set_enabled(true, GENERATION);
    engine.apply_visual_config(config);
    engine.handle_depth_event(DepthEvent::Snapshot {
        symbol: "WINV26".to_owned(),
        generation: GENERATION,
        observed_at_ms: 999,
        effective_at_ms: 999,
        price_step: Some(Decimal::ONE),
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(95), Decimal::from(50)).unwrap()],
            vec![BookLevel::new(Decimal::from(108), Decimal::from(40)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 10,
            },
        ),
    });
    engine.record_trade(&print());
    engine
}

/// A confirmation: the book unchanged, its clock moved to `book_ms`.
fn confirm(engine: &mut BookEngine, update_id: u64, book_ms: i64) {
    engine.handle_depth_event(DepthEvent::Update {
        symbol: "WINV26".to_owned(),
        generation: GENERATION,
        event_time_ms: book_ms,
        delta: BookDelta::new(update_id, update_id, Vec::new(), Vec::new()),
    });
}

fn request(now_ms: i64) -> ProjectionRequest {
    let mut bar = Bar::opened_by(&print());
    bar.close_time = PRINT_MS;
    ProjectionRequest {
        timeline_revision: 0,
        first_bar_index: 0,
        zoom_slots: 0,
        closed: Vec::new(),
        partial: Some(bar),
        lane: true,
        on_newest_bar: true,
        lane_reference_ms: Some(6_000),
        lane_now_ms: Some(now_ms),
        lane_end_cap_ms: None,
        price_range: (90.0, 115.0),
        dot_zoom: Some(DotZoom {
            native_tape: true,
            tape_window_ms: 100,
            tape_level_ticks: 1,
            candle_level_ticks: 1,
            lane_bars: vec![(PRINT_MS, now_ms)],
            tape_lead_share: 0.0,
        }),
    }
}

/// One frame as the chart draws it: where the book ends, where the edge is,
/// and the bands past the last confirmation.
struct Frame {
    now_ms: i64,
    /// Where the latest confirmation sits on this frame's own lane.
    book_x: Option<f64>,
    book_ms: Option<i64>,
    heat_end_x: f64,
    edge_x: f64,
    carried: Vec<HeatmapCell>,
    observed: Vec<HeatmapCell>,
    /// What the pane says of the book's age on this frame.
    aged: Option<String>,
    /// The frame's gaps: where each lies on the lane, and why.
    gaps: Vec<(f64, f64, String)>,
    /// Where an instant sits on this frame's own lane.
    lane_x: f64,
}

impl Frame {
    fn x(&self, time_ms: i64) -> f64 {
        let unit = (time_ms - (self.now_ms - WINDOW_MS)) as f64 / WINDOW_MS as f64;
        self.lane_x + unit.clamp(0.0, 1.0) * (1.0 - self.lane_x)
    }

    /// The lane's bands of the level at `price`, oldest first.
    fn level(&self, price: i64) -> Vec<&HeatmapCell> {
        let mut bands: Vec<_> = (self.observed.iter().chain(&self.carried))
            .filter(|cell| cell.price_bucket == Decimal::from(price) && cell.x1 > cell.x0)
            .collect();
        bands.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        bands
    }
}

/// Run `frames` frames of a tape clock at 60 fps from `start_ms`, the book
/// confirming every 50 ms while `confirming(book_ms)` says it does, its
/// stamps `lag_ms` behind the tape clock.
fn run(
    engine: &mut BookEngine,
    start_ms: i64,
    frames: i64,
    lag_ms: i64,
    confirming: impl Fn(i64) -> bool,
) -> Vec<Frame> {
    run_paced(engine, start_ms, frames, lag_ms, &[CONFIRM_MS], confirming)
}

/// [`run`], the book confirming after each of `gaps_ms` in turn, over and
/// over: a slow book confirms when somebody changes it, not on a clock.
fn run_paced(
    engine: &mut BookEngine,
    start_ms: i64,
    frames: i64,
    lag_ms: i64,
    gaps_ms: &[i64],
    confirming: impl Fn(i64) -> bool,
) -> Vec<Frame> {
    let mut gaps = gaps_ms.iter().copied().cycle();
    let mut gap = move || gaps.next().expect("a pace has a gap");
    let started = Instant::now();
    let mut cadence = crate::book_worker::SettledCadence::default();
    let mut update_id = engine
        .history
        .book()
        .last_update_id()
        .map_or(11, |id| id + 1);
    let mut next_confirm = engine.history.latest_book_ms().unwrap_or(PRINT_MS) + gap();
    (0..frames)
        .map(|frame| {
            let now_ms = start_ms + frame * FRAME_MS;
            while next_confirm <= now_ms - lag_ms {
                if confirming(next_confirm) {
                    confirm(engine, update_id, next_confirm);
                    update_id += 1;
                }
                next_confirm += gap();
            }
            let cache_now =
                started + Duration::from_millis(u64::try_from(frame * FRAME_MS).unwrap());
            let visible = cadence
                .project(engine, &request(now_ms), cache_now, || cache_now)
                .expect("the tape projects");
            let projection = &visible.projection;
            let edge_x = projection.live_now_x.expect("a lane has an edge");
            let lane_x = (visible.slot_count as f64 - 1.0) / visible.slot_count as f64;
            let book_ms = engine.history.latest_book_ms();
            let book_x = book_ms.map(|book_ms| {
                let unit = (book_ms - (now_ms - WINDOW_MS)) as f64 / WINDOW_MS as f64;
                lane_x + unit.clamp(0.0, 1.0) * (1.0 - lane_x)
            });
            // The lane's own runs: the current book's rows stand at the edge
            // for the strip's preview and claim no lane time.
            let (carried, observed): (Vec<_>, Vec<_>) = projection
                .cells
                .iter()
                .filter(|cell| !cell.current_book)
                .cloned()
                .partition(|cell| cell.carried);
            Frame {
                now_ms,
                book_x,
                book_ms,
                heat_end_x: projection
                    .cells
                    .iter()
                    .map(|cell| cell.x1)
                    .fold(f64::NEG_INFINITY, f64::max),
                edge_x,
                carried,
                observed,
                aged: book_age_caption(projection.current_book, Some(now_ms)),
                gaps: (projection.gaps.iter())
                    .map(|gap| (gap.x0, gap.x1, gap.reason.clone()))
                    .collect(),
                lane_x,
            }
        })
        .collect()
}

/// A trade stall with the book streaming: a held window stops the heat at its cap
/// though the book has gone on past it, and the published facts show both, which
/// is what the seam's "book held at" and the heatmap scope are read from.
#[test]
fn a_held_window_stops_the_heat_at_its_cap_while_the_book_goes_on() {
    let mut engine = engine();
    let cap_ms = PRINT_MS + WINDOW_MS * 45 / 100;
    let first_id = engine
        .history
        .book()
        .last_update_id()
        .map_or(11, |id| id + 1);
    let confirmations = (PRINT_MS + CONFIRM_MS..=3_000).step_by(50);
    for (update_id, book_ms) in (first_id..).zip(confirmations) {
        confirm(&mut engine, update_id, book_ms);
    }
    let capped = ProjectionRequest {
        lane_end_cap_ms: Some(cap_ms),
        ..request(3_000)
    };
    let visible = engine
        .project(&capped, SettledAge::Due)
        .expect("the tape projects");
    let edge = visible.live_edge.expect("a lane");
    assert_eq!(edge.now_ms, cap_ms);
    assert_eq!(
        visible.projection.lane_ms,
        Some((cap_ms - edge.window_ms, cap_ms)),
        "the projection records the lane window its book was placed on"
    );
    let edge_x = visible.projection.live_now_x.expect("a lane has an edge");
    let heat_end_x = visible
        .projection
        .cells
        .iter()
        .map(|cell| cell.x1)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(heat_end_x <= edge_x + EPSILON, "{heat_end_x} past {edge_x}");
    assert_eq!(engine.history.latest_book_ms(), Some(3_000));
    assert!(
        engine.published().live_end_ms > Some(cap_ms),
        "the newest event says the book went on"
    );
}

/// Trader 2026-10-09, WIN on a 282-408 ms tape: the heat ended 17-152 ms
/// short of the lane's edge, the stretch after it empty, though the book was
/// streaming and connected. The book's stamps run behind the tape clock by
/// how late the last print reached the bridge, and the settled half is
/// re-cut only once per projection interval. Neither is a missing book: the
/// last confirmed book is the book until the next one says otherwise.
#[test]
fn a_confirming_book_reaches_the_live_edge_in_every_frame() {
    let mut engine = engine();
    for lag_ms in [0, 17, 106, 152] {
        for (index, frame) in run(&mut engine, 2_000 + lag_ms * 100, 40, lag_ms, |_| true)
            .iter()
            .enumerate()
        {
            assert!(
                (frame.heat_end_x - frame.edge_x).abs() < EPSILON,
                "lag {lag_ms} ms, frame {index}: heat ends at {} short of the edge {}",
                frame.heat_end_x,
                frame.edge_x
            );
            let observed_end = frame
                .observed
                .iter()
                .map(|cell| cell.x1)
                .fold(f64::NEG_INFINITY, f64::max);
            let book_x = frame.book_x.expect("the book confirmed");
            assert!(
                (observed_end - book_x).abs() < EPSILON,
                "lag {lag_ms} ms, frame {index} at {}: observed depth ends at {observed_end},                  the latest confirmation is at {book_x} on this frame's clock",
                frame.now_ms
            );
        }
    }
}

/// A quiet symbol has a slow book: a level nobody changed still stands. With
/// an update every 0.3 to 1.1 s, both walls reach the live edge in every
/// frame, at one strength from the first frame to the last.
#[test]
fn a_slow_book_reaches_the_live_edge_in_every_frame() {
    let mut engine = engine();
    let pace = [300, 1_100, 700, 450, 900];
    let frames = run_paced(&mut engine, 2_000, 600, 0, &pace, |_| true);
    let mut empty_edges = Vec::new();
    let mut strengths = std::collections::BTreeSet::new();
    for (index, frame) in frames.iter().enumerate() {
        for price in [95, 108] {
            match frame.level(price).last() {
                Some(band) if (band.x1 - frame.edge_x).abs() < EPSILON => {
                    strengths.extend(
                        (frame.level(price).iter()).map(|band| (price, band.alpha.to_bits())),
                    );
                }
                _ => empty_edges.push((index, frame.now_ms, price)),
            }
        }
    }
    assert!(
        empty_edges.is_empty(),
        "{} of {} frames drew a wall short of the live edge, the first {:?}",
        empty_edges.len(),
        frames.len(),
        empty_edges.first()
    );
    assert_eq!(
        strengths.len(),
        2,
        "each wall keeps one strength, observed or carried: {strengths:?}"
    );
}

/// The stretch after the last update is labelled carried and drawn as strong
/// as the same level observed: the next update confirms it with no change on
/// screen.
#[test]
fn the_carried_stretch_is_labelled_and_as_strong_as_the_observed() {
    let mut engine = engine();
    let frames = run(&mut engine, 3_000, 30, 120, |_| true);
    let frame = frames.last().unwrap();
    assert!(
        !frame.carried.is_empty(),
        "the walls are carried to the edge"
    );
    for carried in &frame.carried {
        let observed = frame
            .observed
            .iter()
            .filter(|cell| cell.side == carried.side && cell.price_bucket == carried.price_bucket)
            .max_by(|a, b| a.x1.total_cmp(&b.x1))
            .expect("a carried band continues an observed one");
        assert!(
            (observed.x1 - carried.x0).abs() < EPSILON,
            "no seam between them"
        );
        assert!((carried.x1 - frame.edge_x).abs() < EPSILON);
        assert_eq!(carried.quantity, observed.quantity);
        assert_eq!(carried.alpha, observed.alpha);
    }
}

/// A link that died with nobody reporting it looks like a book with no
/// update: the walls are held to the live edge, and from five seconds on the
/// frame says how old the book is, counted from its last update.
#[test]
fn a_silent_book_is_held_to_the_edge_and_says_its_age() {
    let mut engine = engine();
    let stop_ms = 1_999;
    let frames = run(&mut engine, 2_000, 500, 0, |book_ms| book_ms <= stop_ms);
    let mut said = 0;
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame.book_ms, Some(stop_ms));
        assert!(!frame.carried.is_empty(), "frame {index}: the walls held");
        assert!(
            (frame.heat_end_x - frame.edge_x).abs() < EPSILON,
            "frame {index}"
        );
        let age_ms = frame.now_ms - stop_ms;
        let expected = (age_ms >= 5_000).then(|| format!("Book {} s old", age_ms / 1_000));
        assert_eq!(frame.aged, expected, "frame {index}, {age_ms} ms after");
        said += usize::from(frame.aged.is_some());
    }
    assert!(
        said > 0,
        "the run outlived the silence the caption waits for"
    );
}

/// The one case where drawn heat may change: it was never recorded. When the
/// next snapshot opens a new generation after a silence, the stretch held
/// since the last real update is a marked gap, not heat.
#[test]
fn a_new_generation_turns_the_held_stretch_into_a_marked_gap() {
    let mut engine = engine();
    let stop_ms = 1_999;
    let held = run(&mut engine, 2_000, 12, 0, |book_ms| book_ms <= stop_ms);
    let before = held.last().unwrap();
    assert!((before.heat_end_x - before.edge_x).abs() < EPSILON);
    let snapshot_ms = 2_200;
    engine.handle_depth_event(DepthEvent::Snapshot {
        symbol: "WINV26".to_owned(),
        generation: GENERATION + 1,
        observed_at_ms: snapshot_ms,
        effective_at_ms: snapshot_ms,
        price_step: Some(Decimal::ONE),
        snapshot: BookSnapshot::new(
            900,
            vec![BookLevel::new(Decimal::from(95), Decimal::from(50)).unwrap()],
            vec![BookLevel::new(Decimal::from(108), Decimal::from(40)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 10,
            },
        ),
    });
    let after = run(&mut engine, 2_250, 1, 0, |_| false);
    let frame = &after[0];
    let (from, to) = (frame.x(stop_ms), frame.x(snapshot_ms));
    assert!(to - from > 0.0, "the silence is on the lane");
    for price in [95, 108] {
        let bands = frame.level(price);
        assert!(
            (bands.iter()).all(|band| band.x1 <= from + EPSILON || band.x0 >= to - EPSILON),
            "{price}: no heat over the stretch nobody recorded: {bands:?}"
        );
        let newest = bands.last().expect("the new book is drawn");
        assert!((newest.x0 - to).abs() < EPSILON && (newest.x1 - frame.edge_x).abs() < EPSILON);
    }
    assert!(
        (frame.gaps.iter()).any(|(x0, x1, reason)| {
            (x0 - from).abs() < EPSILON
                && (x1 - to).abs() < EPSILON
                && reason == "snapshot_replaced"
        }),
        "the stretch is a marked gap: {:?}",
        frame.gaps
    );
}

/// A late update confirms the held stretch: a level it did not touch is drawn
/// as before, and the level it changed changes from the update's own time on,
/// never back over the stretch held before it.
#[test]
fn a_late_update_changes_a_level_only_from_its_own_time_on() {
    let mut engine = engine();
    let (stop_ms, update_ms, now_ms) = (1_999, 2_200, 2_280);
    run(&mut engine, 2_000, 12, 0, |book_ms| book_ms <= stop_ms);
    let drawn = |frame: &Frame, price: i64| -> Vec<(f64, f64, u32)> {
        // Bands of one strength that touch are one piece on screen.
        let mut pieces: Vec<(f64, f64, u32)> = Vec::new();
        for band in frame.level(price) {
            let piece = (band.x0, band.x1, band.alpha.to_bits());
            match pieces.last_mut() {
                Some(last) if (last.1 - piece.0).abs() < EPSILON && last.2 == piece.2 => {
                    last.1 = piece.1;
                }
                _ => pieces.push(piece),
            }
        }
        pieces
    };
    let before = run(&mut engine, now_ms, 1, 0, |_| false).remove(0);
    let last_id = engine.history.book().last_update_id().unwrap();
    engine.handle_depth_event(DepthEvent::Update {
        symbol: "WINV26".to_owned(),
        generation: GENERATION,
        event_time_ms: update_ms,
        delta: BookDelta::new(
            last_id + 1,
            last_id + 1,
            vec![BookLevel::new(Decimal::from(95), Decimal::from(80)).unwrap()],
            Vec::new(),
        ),
    });
    let after = run(&mut engine, now_ms, 1, 0, |_| false).remove(0);
    assert_eq!(after.book_ms, Some(update_ms));
    assert_eq!(
        drawn(&before, 108),
        drawn(&after, 108),
        "the untouched wall is drawn as before"
    );
    let was = drawn(&before, 95);
    assert_eq!(was.len(), 1, "one held wall: {was:?}");
    let at = after.x(update_ms);
    let (grown, kept): (Vec<_>, Vec<_>) =
        (after.level(95).into_iter()).partition(|band| band.quantity == Decimal::from(80));
    assert!(
        (kept.iter()).all(|band| band.x1 <= at + EPSILON && band.alpha.to_bits() == was[0].2),
        "the wall as it was held, up to the update: {kept:?}"
    );
    let reach = |bands: &[&HeatmapCell]| {
        let from = bands
            .iter()
            .map(|band| band.x0)
            .fold(f64::INFINITY, f64::min);
        let to = bands
            .iter()
            .map(|band| band.x1)
            .fold(f64::NEG_INFINITY, f64::max);
        (from, to)
    };
    let (kept, grown) = (reach(&kept), reach(&grown));
    assert!((kept.0 - was[0].0).abs() < EPSILON && (kept.1 - at).abs() < EPSILON);
    assert!((grown.0 - at).abs() < EPSILON && (grown.1 - after.edge_x).abs() < EPSILON);
}

/// A disconnect opens a gap: nothing is carried across it.
#[test]
fn a_gap_is_never_carried_across() {
    let mut engine = engine();
    run(&mut engine, 2_000, 10, 0, |_| true);
    engine.handle_depth_event(DepthEvent::Status {
        symbol: "WINV26".to_owned(),
        generation: GENERATION,
        status: DepthStatus::Disconnected {
            error_class: "transport_closed",
        },
    });
    let frames = run(&mut engine, 2_200, 5, 0, |_| false);
    for (index, frame) in frames.iter().enumerate() {
        assert!(frame.carried.is_empty(), "frame {index}: nothing carried");
        assert!(frame.heat_end_x < frame.edge_x - EPSILON, "frame {index}");
    }
}

/// The live book's cost on one fixed scenario, for the performance gate: a
/// BTC-shaped book (80 levels a side on its 1 USD capture grid, 40 of them
/// changing every 100 ms, five minutes recorded), depth time-averaging on, a two-minute
/// lane, the book stamped 5 ms ahead of the trade-anchored clock, a request
/// and a pane frame every 16 ms for ten seconds. Prints the worker's Project
/// cost per request and the pane's per-frame book work. Ignored: a
/// measurement, not an assertion.
#[test]
#[ignore]
fn bench_the_live_book_on_the_worker_and_the_render_thread() {
    const SYMBOL: &str = "BTCUSDT";
    const LEVELS: i64 = 80;
    const CHANGES: i64 = 40;
    const BEAT_MS: i64 = 100;
    const PRINT_EVERY_MS: i64 = 500;
    const LANE_MS: i64 = 120_000;
    const BAR_MS: i64 = 15_000;
    const AHEAD_MS: i64 = 5;
    const RECORDED_MS: i64 = 300_000;
    const FRAMES: i64 = 600;
    let tick = Decimal::new(1, 1);
    let spacing = Decimal::ONE;
    let mid = Decimal::from(60_000);
    let mut config = HeatmapConfig {
        price_grouping: tick,
        show_depth: true,
        ..config()
    };
    config.live_lane.window = crate::LaneWindow::Fixed { ms: LANE_MS };
    config.live_lane.depth_time_averaging = true;
    let price = |bid: bool, index: i64| {
        if bid {
            mid - spacing * Decimal::from(index + 1)
        } else {
            mid + spacing * Decimal::from(index)
        }
    };
    // Every touch moves a level past the capture's churn band, so each beat
    // cuts a run per touched level, as a busy BTC book does.
    let quantity = |bid: bool, index: i64, high: bool| {
        Decimal::new(
            10 + i64::from(high) * 40 + (index * 13 + i64::from(bid) * 5) % 7,
            1,
        )
    };
    let mut engine = BookEngine::new(SYMBOL);
    engine.set_enabled(true, GENERATION);
    engine.apply_visual_config(config.clone());
    let side = |bid: bool, step: i64| -> Vec<BookLevel> {
        (0..LEVELS)
            .map(|index| BookLevel::new(price(bid, index), quantity(bid, index, step > 0)).unwrap())
            .collect()
    };
    engine.handle_depth_event(DepthEvent::Snapshot {
        symbol: SYMBOL.to_owned(),
        generation: GENERATION,
        observed_at_ms: 0,
        effective_at_ms: 0,
        price_step: Some(tick),
        snapshot: BookSnapshot::new(
            1,
            side(true, 0),
            side(false, 0),
            BookCoverage::Limited {
                levels_per_side: LEVELS as usize,
            },
        ),
    });
    let mut high = vec![false; 2 * LEVELS as usize];
    let mut beat = |engine: &mut BookEngine, step: i64| {
        let (mut bids, mut asks) = (Vec::new(), Vec::new());
        for change in 0..CHANGES {
            let (bid, index) = (change % 2 == 0, (step * 3 + change) % LEVELS);
            let toggle = &mut high[usize::try_from(index + i64::from(bid) * LEVELS).unwrap()];
            *toggle = !*toggle;
            let level = BookLevel::new(price(bid, index), quantity(bid, index, *toggle)).unwrap();
            if bid {
                bids.push(level)
            } else {
                asks.push(level)
            }
        }
        let id = u64::try_from(step + 1).unwrap();
        engine.handle_depth_event(DepthEvent::Update {
            symbol: SYMBOL.to_owned(),
            generation: GENERATION,
            event_time_ms: step * BEAT_MS,
            delta: BookDelta::new(id, id, bids, asks),
        });
        if (step * BEAT_MS) % PRINT_EVERY_MS == 0 {
            engine.record_trade(&Trade {
                agg_id: u64::try_from(step).unwrap(),
                timestamp_ms: step * BEAT_MS - AHEAD_MS,
                price: mid,
                quantity: Decimal::new(1, 2),
                side: if step % 2 == 0 { Side::Buy } else { Side::Sell },
            });
        }
    };
    let mut step = 1;
    while step * BEAT_MS <= RECORDED_MS {
        beat(&mut engine, step);
        step += 1;
    }
    let bar = |open_time: i64, close_time: i64| Bar {
        open_time,
        close_time,
        open: mid,
        high: mid + Decimal::ONE,
        low: mid - Decimal::ONE,
        close: mid,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    };
    let closed: Vec<Bar> = (0..RECORDED_MS / BAR_MS)
        .map(|index| bar(index * BAR_MS, (index + 1) * BAR_MS - 1))
        .collect();
    let mut pane = crate::pane_tape::PaneTape::default();
    let started = Instant::now();
    let mut cadence = crate::book_worker::SettledCadence::default();
    let (mut worker, mut render) = (Duration::ZERO, Duration::ZERO);
    let mut live_ms = 0.0_f64;
    let (mut copies, mut cells, mut averaged) = (0, 0, 0);
    for frame in 0..FRAMES {
        let now_ms = RECORDED_MS + frame * FRAME_MS;
        while step * BEAT_MS <= now_ms + AHEAD_MS {
            beat(&mut engine, step);
            step += 1;
        }
        let request = ProjectionRequest {
            timeline_revision: 1,
            first_bar_index: 0,
            zoom_slots: 0,
            closed: closed.clone(),
            partial: Some(bar(RECORDED_MS, now_ms)),
            lane: true,
            on_newest_bar: true,
            lane_reference_ms: Some(BAR_MS),
            lane_now_ms: Some(now_ms),
            lane_end_cap_ms: None,
            price_range: (59_900.0, 60_100.0),
            dot_zoom: Some(DotZoom {
                native_tape: true,
                tape_window_ms: 100,
                tape_level_ticks: 1,
                candle_level_ticks: 1,
                lane_bars: vec![(RECORDED_MS, now_ms)],
                tape_lead_share: 0.0,
            }),
        };
        let cache_now = started + Duration::from_millis(u64::try_from(frame * FRAME_MS).unwrap());
        let began = Instant::now();
        let published = cadence
            .project(&mut engine, &request, cache_now, Instant::now)
            .expect("the lane projects");
        worker += began.elapsed();
        live_ms += f64::from(engine.stats.live_ms);
        let began = Instant::now();
        let shown = pane
            .complete_frame(&config, &request, Some(&published))
            .expect("the pane draws");
        render += began.elapsed();
        copies += usize::from(!Arc::ptr_eq(&shown, &published));
        cells = published.projection.cells.len();
        averaged = published
            .projection
            .cells
            .iter()
            .filter(|cell| cell.time_averaged)
            .count();
    }
    let frames = u32::try_from(FRAMES).unwrap();
    eprintln!(
        "BENCH live_book worker_ms_per_request={:.3} live_half_ms_per_request={:.3} \
         render_us_per_frame={:.2} cells={cells} averaged={averaged} copied_frames={copies} \
         runs={}",
        worker.as_secs_f64() * 1000.0 / f64::from(frames),
        live_ms / f64::from(frames),
        render.as_secs_f64() * 1_000_000.0 / f64::from(frames),
        engine.history.archived_run_count(),
    );
}

#[path = "engine_live_strip_tests.rs"]
mod live_strip_tests;

/// How far right the pane paints the walls at 95 and 108 with its clock at
/// `painted_ms`, `1.0` being the live edge: the frame moved onto that clock
/// as the painter moves it, the shorter of the two walls. Unless `averaged`,
/// the current rows are the forward preview, no heat on the lane.
fn painted_reach(visible: &VisibleOrderflow, painted_ms: i64, averaged: bool) -> f64 {
    let own = visible.live_edge.expect("a lane");
    let edge = crate::LiveEdge::new(painted_ms, own.window_ms);
    let map = crate::projection::MarketTransform::on_clock(
        &visible.projection,
        Some(edge),
        visible.slot_count,
    )
    .carrying_to_now(&visible.projection);
    let wall = |price: i64| {
        (visible.projection.cells.iter())
            .filter(|cell| cell.price_bucket == Decimal::from(price))
            .filter(|cell| averaged || !cell.current_book)
            .filter_map(|cell| map.cell_on(cell, false))
            .map(|cell| cell.x1)
            .fold(f64::NEG_INFINITY, f64::max)
    };
    wall(95).min(wall(108))
}

/// What a quiet symbol's pane is set up with, beyond the plain tape.
#[derive(Debug, Clone, Copy, Default)]
struct Quiet {
    averaging: bool,
    window_ms: Option<i64>,
    lead_share: f64,
    /// The quiet-tape hold: the lane stops at 45% of its window past the print.
    hold: bool,
    /// The book confirms every 0.6 s until this long before the first 30 s
    /// chunk of market time ends, then never; the frames go on to this clock.
    across: Option<(i64, i64)>,
    /// The forward preview of the current book, past the live edge.
    preview: bool,
}

/// The frames, of 800 at 60 fps with no print after the first, on which a
/// wall stops short of the live edge, and the first of them. The book
/// confirms every 0.6 s, is silent for 2 s, confirms again and is silent for
/// 5 s: past the second the engine slides a built frame for.
fn bare_frames(quiet: Quiet) -> (usize, Option<String>) {
    let mut config = config();
    config.live_lane.depth_time_averaging = quiet.averaging;
    config.live_lane.forward_book_preview = quiet.preview;
    if let Some(ms) = quiet.window_ms {
        config.live_lane.window = crate::LaneWindow::Fixed { ms };
    }
    let window_ms = quiet.window_ms.unwrap_or(WINDOW_MS);
    let cap_ms = quiet.hold.then(|| PRINT_MS + window_ms * 45 / 100);
    let mut engine = engine_with(config);
    let started = Instant::now();
    let mut cadence = crate::book_worker::SettledCadence::default();
    let confirms: Vec<i64> = match quiet.across {
        Some((before_ms, _)) => {
            let last_ms = CHUNK_MS - before_ms;
            let mut at: Vec<i64> = (PRINT_MS + 600..last_ms).step_by(600).collect();
            at.push(last_ms);
            at
        }
        None => [600, 600, 600, 600, 600, 600, 2_000, 600, 600, 5_000, 600]
            .iter()
            .scan(PRINT_MS, |book_ms, gap_ms| {
                *book_ms += gap_ms;
                Some(*book_ms)
            })
            .collect(),
    };
    let frames = quiet
        .across
        .map_or(800, |(_, until_ms)| until_ms / FRAME_MS);
    let mut confirms = confirms.into_iter();
    let mut next_confirm = confirms.next();
    let mut update_id = 11;
    let (mut bare, mut first) = (0, None);
    for frame in 0..frames {
        let now_ms = PRINT_MS + FRAME_MS + frame * FRAME_MS;
        while let Some(at_ms) = next_confirm.filter(|at_ms| *at_ms <= now_ms) {
            confirm(&mut engine, update_id, at_ms);
            update_id += 1;
            next_confirm = confirms.next();
        }
        let mut ask = ProjectionRequest {
            lane_end_cap_ms: cap_ms,
            ..request(now_ms)
        };
        if let Some(zoom) = ask.dot_zoom.as_mut() {
            zoom.tape_lead_share = quiet.lead_share;
        }
        let cache_now = started + Duration::from_millis(u64::try_from(frame * FRAME_MS).unwrap());
        let visible = cadence
            .project(&mut engine, &ask, cache_now, || cache_now)
            .expect("the tape projects");
        let painted_ms = cap_ms.map_or(now_ms, |cap_ms| now_ms.min(cap_ms));
        let reach = painted_reach(&visible, painted_ms, quiet.averaging);
        if reach < 1.0 - 1e-6 {
            bare += 1;
            let book_ms = engine.history.latest_book_ms();
            first.get_or_insert_with(|| {
                format!("frame {frame}, clock {now_ms}, book {book_ms:?}: reach {reach}")
            });
        }
    }
    (bare, first)
}

/// Trader 2026-12-23, CAKEUSDT at rest: the book updated every 0.6 s, then
/// once not for 2 s, and the tape's heat stopped 1.4 s short of the live
/// edge over its full height until the next update.
#[test]
fn a_book_silent_past_a_second_stays_at_the_live_edge() {
    assert_eq!(bare_frames(Quiet::default()), (0, None));
}

#[test]
fn an_averaged_book_silent_past_a_second_stays_at_the_live_edge() {
    let quiet = Quiet {
        averaging: true,
        ..Quiet::default()
    };
    assert_eq!(bare_frames(quiet), (0, None));
}

#[test]
fn a_long_tape_with_a_book_silent_past_a_second_stays_at_the_live_edge() {
    let quiet = Quiet {
        window_ms: Some(20_000),
        ..Quiet::default()
    };
    assert_eq!(bare_frames(quiet), (0, None));
}

#[test]
fn a_tape_with_an_inset_and_a_book_silent_past_a_second_stays_at_the_live_edge() {
    let quiet = Quiet {
        window_ms: Some(20_000),
        lead_share: 0.25,
        ..Quiet::default()
    };
    assert_eq!(bare_frames(quiet), (0, None));
}

#[test]
fn a_held_tape_with_a_book_silent_past_a_second_stays_at_its_edge() {
    let quiet = Quiet {
        window_ms: Some(20_000),
        hold: true,
        ..Quiet::default()
    };
    assert_eq!(bare_frames(quiet), (0, None));
}

#[test]
fn an_averaged_long_tape_with_an_inset_stays_at_the_live_edge_through_a_silence() {
    let quiet = Quiet {
        averaging: true,
        window_ms: Some(20_000),
        lead_share: 0.25,
        ..Quiet::default()
    };
    assert_eq!(bare_frames(quiet), (0, None));
}

/// Trader 2026-12-23, CAKEUSDT at 22:27:00: the book was silent across the
/// half minute, and the heat stopped there until its next update.
#[test]
fn a_book_silent_across_a_chunks_end_stays_at_the_live_edge() {
    for window_ms in [None, Some(20_000)] {
        for across in [
            (100, 33_000),
            (1_000, 33_000),
            (6_000, 33_000),
            (1_000, 63_000),
        ] {
            for preview in [false, true] {
                let quiet = Quiet {
                    window_ms,
                    across: Some(across),
                    preview,
                    ..Quiet::default()
                };
                let bare = bare_frames(quiet);
                assert_eq!(bare, (0, None), "{window_ms:?} {across:?} {preview}");
            }
        }
    }
}

#[test]
fn a_wall_held_across_a_chunks_end_is_drawn_once_and_whole() {
    let mut engine = engine_with(config());
    confirm(&mut engine, 11, CHUNK_MS - 100);
    let now = Instant::now();
    let visible = crate::book_worker::SettledCadence::default()
        .project(&mut engine, &request(CHUNK_MS + 100), now, || now)
        .expect("the tape projects");
    let mut wall: Vec<(f64, f64)> = (visible.projection.cells.iter())
        .filter(|cell| cell.price_bucket == Decimal::from(95) && !cell.current_book)
        .map(|cell| (cell.x0, cell.x1))
        .collect();
    wall.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(
        wall.len() > 1,
        "a band each side of the chunk's end: {wall:?}"
    );
    for pair in wall.windows(2) {
        let seam = pair[1].0 - pair[0].1;
        assert!(seam >= -EPSILON, "one band over another: {wall:?}");
        assert!(seam <= EPSILON, "a hole between two bands: {wall:?}");
    }
}
