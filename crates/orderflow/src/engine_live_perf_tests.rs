//! A full-depth book (Cedro WIN: ~700 bid and ~960 ask levels, a 2-point
//! capture bucket, ~30 depth deltas a second) recorded for fifteen minutes,
//! then projected as the worker does: the live half per request, the settled
//! half per pan. The timing test is manual; the drag test pins that every
//! drag frame is built where it is, the frame a fresh engine draws.
use super::*;
use crate::book_worker::test_support::{native_tape_config as config, native_tape_request};
use quantick_engine::{Side, Trade};
use quantick_orderbook::{BookCoverage, BookDelta, BookSnapshot};
use std::collections::BTreeMap;
use std::hint::black_box;

#[path = "engine_bar_dots_tests.rs"]
mod bar_dots_tests;
#[path = "engine_held_fold_tests.rs"]
mod held_fold_tests;
#[path = "engine_lane_slide_tests.rs"]
mod lane_slide_tests;
#[path = "live_half_budget_tests.rs"]
mod live_half_budget_tests;
#[path = "engine_live_reuse_tests.rs"]
mod live_reuse_tests;
#[path = "engine_live_strip_paced_tests.rs"]
mod live_strip_paced_tests;
#[path = "engine_mark_blocks_tests.rs"]
mod mark_blocks_tests;
#[path = "engine_open_bar_tests.rs"]
mod open_bar_tests;
#[path = "engine_pieces_tests.rs"]
mod pieces_tests;
#[path = "engine_price_pan_tests.rs"]
mod price_pan_tests;
#[path = "engine_reduction_hold_tests.rs"]
mod reduction_hold_tests;
#[path = "engine_settled_blocks_tests.rs"]
mod settled_blocks_tests;
#[path = "engine_settled_idle_tests.rs"]
mod settled_idle_tests;
#[path = "engine_settled_lead_tests.rs"]
mod settled_lead_tests;
#[path = "engine_settled_tiles_tests.rs"]
mod settled_tiles_tests;
#[path = "engine_sides_tests.rs"]
mod sides_tests;

#[path = "pane_frame_budget_tests.rs"]
mod pane_frame_budget_tests;
#[path = "tape_pan_budget_tests.rs"]
mod tape_pan_budget_tests;

const GENERATION: u64 = 1;
const TICK: i64 = 5;
const MID: i64 = 130_000;
const BID_LEVELS: i64 = 700;
const ASK_LEVELS: i64 = 960;
const START_MS: i64 = 1_000;
const DELTA_MS: i64 = 33;
/// ~90 prints a second, the rate a busy WIN morning reaches.
const PRINTS_PER_DELTA: i64 = 3;
/// The first level, in ticks from the touch, that no request here draws:
/// the price rows reach a screen past the ±30-tick axis.
const OFF_ROWS_DEPTH: i64 = 100;
const BAR_MS: i64 = 60_000;

/// A deterministic stream of numbers, so every run records the same session.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, bound: i64) -> i64 {
        i64::try_from(self.next() % u64::try_from(bound).unwrap()).unwrap()
    }
}

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
}

/// The recorded session and the bars its prints built.
struct Session {
    engine: BookEngine,
    bars: Vec<Bar>,
    latest_ms: i64,
    random: Lcg,
    update_id: u64,
    agg_id: u64,
    step: i64,
    /// Changes per delta at levels no row draws, on top of the usual four.
    off_rows_changes: usize,
    /// A bid price no delta changes: it rests from the snapshot on.
    resting_bid: Option<i64>,
    /// The cache clock's origin: market milliseconds are added to it.
    epoch: Instant,
}

fn session(minutes: i64, averaging: bool, window_ms: i64) -> Session {
    session_with(minutes, config(averaging, window_ms))
}

/// [`session`] recorded under `config`.
fn session_with(minutes: i64, config: HeatmapConfig) -> Session {
    session_churning(minutes, config, 0, None)
}

/// [`session_with`], with `off_rows_changes` more changes a delta deep in
/// the book, outside every request's price rows, and `resting_bid` never
/// changed.
fn session_churning(
    minutes: i64,
    config: HeatmapConfig,
    off_rows_changes: usize,
    resting_bid: Option<i64>,
) -> Session {
    let mut engine = BookEngine::new("WINZ26");
    // One build reads a window whole; `pieces_tests` reads in pieces.
    engine.piece_runs = usize::MAX;
    engine.set_enabled(true, GENERATION);
    engine.apply_visual_config(config);
    let mut random = Lcg(7);
    let bids = (0..BID_LEVELS)
        .map(|index| level(MID - index * TICK, 5 + random.below(200)))
        .collect();
    let asks = (0..ASK_LEVELS)
        .map(|index| level(MID + TICK + index * TICK, 5 + random.below(200)))
        .collect();
    engine.handle_depth_event(DepthEvent::Snapshot {
        symbol: "WINZ26".to_owned(),
        generation: GENERATION,
        observed_at_ms: START_MS,
        effective_at_ms: START_MS,
        price_step: None,
        snapshot: BookSnapshot::new(10, bids, asks, BookCoverage::Full),
    });
    let mut session = Session {
        engine,
        bars: Vec::new(),
        latest_ms: START_MS,
        random,
        update_id: 11,
        agg_id: 1,
        step: 0,
        off_rows_changes,
        resting_bid,
        epoch: Instant::now(),
    };
    session.advance(minutes * 60_000);
    session
}

impl Session {
    /// The cache clock `after_ms` past the newest event.
    fn clock(&self, after_ms: i64) -> Instant {
        self.epoch
            + std::time::Duration::from_millis(u64::try_from(self.latest_ms + after_ms).unwrap())
    }

    /// Record `span_ms` more of the session: a delta every [`DELTA_MS`], a
    /// print every [`TRADE_EVERY`] deltas.
    fn advance(&mut self, span_ms: i64) {
        let end_ms = self.latest_ms + span_ms;
        while self.latest_ms < end_ms {
            self.delta();
        }
        assert!(
            matches!(self.engine.history.status(), HistoryStatus::Synced { .. }),
            "the fixture keeps the book synchronized"
        );
    }

    fn delta(&mut self) {
        self.latest_ms += DELTA_MS;
        self.step += 1;
        let random = &mut self.random;
        // Three changes near the touch and one anywhere in the book.
        let mut bid_changes = std::collections::BTreeMap::new();
        let mut ask_changes = std::collections::BTreeMap::new();
        for near in [true, true, true, false] {
            let depth = if near {
                random.below(40)
            } else {
                random.below(BID_LEVELS)
            };
            let quantity = 1 + random.below(300);
            if random.below(2) == 0 {
                bid_changes.insert(MID - depth * TICK, quantity);
            } else {
                let depth = depth.min(ASK_LEVELS - 1);
                ask_changes.insert(MID + TICK + depth * TICK, quantity);
            }
        }
        if let Some(price) = self.resting_bid {
            bid_changes.remove(&price);
        }
        for _ in 0..self.off_rows_changes {
            let depth = OFF_ROWS_DEPTH + random.below(BID_LEVELS - OFF_ROWS_DEPTH);
            let quantity = 1 + random.below(300);
            if random.below(2) == 0 {
                bid_changes.insert(MID - depth * TICK, quantity);
            } else {
                ask_changes.insert(MID + TICK + depth * TICK, quantity);
            }
        }
        self.engine.handle_depth_event(DepthEvent::Update {
            symbol: "WINZ26".to_owned(),
            generation: GENERATION,
            event_time_ms: self.latest_ms,
            delta: BookDelta::new(
                self.update_id,
                self.update_id,
                bid_changes.into_iter().map(|(p, q)| level(p, q)).collect(),
                ask_changes.into_iter().map(|(p, q)| level(p, q)).collect(),
            ),
        });
        self.update_id += 1;
        for _ in 0..PRINTS_PER_DELTA {
            let buy = random.below(2) == 0;
            let trade = Trade {
                agg_id: self.agg_id,
                timestamp_ms: self.latest_ms,
                price: Decimal::from(MID + random.below(4) * TICK - TICK),
                quantity: Decimal::from(1 + random.below(20)),
                side: if buy { Side::Buy } else { Side::Sell },
            };
            self.agg_id += 1;
            self.engine.record_trade(&trade);
            match self.bars.last_mut() {
                Some(bar) if trade.timestamp_ms - bar.open_time < BAR_MS => bar.extend(&trade),
                _ => self.bars.push(Bar::opened_by(&trade)),
            }
        }
    }
}

/// The request for bars `from..to` of `bars`; the newest bar is the partial
/// one, and only a slice that holds it draws the lane.
fn request(session: &Session, from: usize, to: usize, revision: u64) -> ProjectionRequest {
    let mut closed = session.bars[from..to].to_vec();
    let partial = if to == session.bars.len() {
        closed.pop()
    } else {
        None
    };
    native_tape_request(
        (from, revision),
        (closed, partial),
        (session.latest_ms, BAR_MS),
        ((MID - 150) as f64, (MID + 150) as f64),
    )
}

fn millis(elapsed: std::time::Duration) -> f64 {
    elapsed.as_secs_f64() * 1_000.0
}

/// Ten seconds of the worker's loop: one delta, then one request at the new
/// edge, the settled half rebuilt whenever its cadence lets it. Returns the
/// mean live and settled milliseconds and the settled rebuild count.
fn worker_loop(session: &mut Session) -> (f64, f64, u64) {
    let builds = session.engine.projection_builds;
    let (mut live, mut settled, mut frames) = (0.0, 0.0, 0_u32);
    let mut cadence = crate::book_worker::SettledCadence::default();
    for _ in 0..(10_000 / DELTA_MS) {
        session.delta();
        let bars = session.bars.len();
        let request = request(session, 0, bars, u64::try_from(bars).unwrap());
        let cache_now = session.clock(0);
        let before = session.engine.projection_builds;
        black_box(cadence.project(&mut session.engine, &request, cache_now, Instant::now));
        live += f64::from(session.engine.stats.live_ms);
        if session.engine.projection_builds > before {
            settled += f64::from(session.engine.stats.projection_ms);
        }
        frames += 1;
    }
    let rebuilt = session.engine.projection_builds - builds;
    (
        live / f64::from(frames),
        settled / (rebuilt.max(1) as f64),
        rebuilt,
    )
}

/// Ten seconds of the pane's clock at 60 frames a second over a book
/// updating ten times a second, each update stamped just behind the clock,
/// projected as the worker does. Returns the worker's milliseconds busy a
/// second and the live halves built.
fn clock_slide(session: &mut Session) -> (f64, u64) {
    let built = session
        .engine
        .published()
        .rebuilds
        .live
        .values()
        .sum::<u64>();
    let mut cadence = crate::book_worker::SettledCadence::default();
    let mut now_ms = session.latest_ms;
    let started = Instant::now();
    for _ in 0..(10_000 / 16) {
        now_ms += 16;
        if session.latest_ms + 105 <= now_ms {
            session.latest_ms = now_ms - 5 - DELTA_MS;
            session.delta();
        }
        let bars = session.bars.len();
        let mut ask = request(session, 0, bars, u64::try_from(bars).unwrap());
        ask.lane_now_ms = Some(now_ms);
        let cache_now = session.clock(now_ms - session.latest_ms);
        black_box(cadence.project(&mut session.engine, &ask, cache_now, Instant::now));
    }
    let builds = session
        .engine
        .published()
        .rebuilds
        .live
        .values()
        .sum::<u64>()
        - built;
    (millis(started.elapsed()) / 10.0, builds)
}

#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn full_depth_projection_cost() {
    for (averaging, window_ms) in [
        (false, 15_000),
        (true, 15_000),
        (false, 180_000),
        (true, 180_000),
        (false, 600_000),
        (false, -600_000),
    ] {
        let built = Instant::now();
        // A negative window is the 600 s tape in a session past retention.
        let mut session = if window_ms < 0 {
            let mut past = config(averaging, -window_ms);
            past.retention_ms = 13 * 60_000;
            session_churning(22, past, 0, Some(MID - 20 * TICK))
        } else {
            session(15, averaging, window_ms)
        };
        session.engine.view.leaves_tape_marks = true;
        let setup_ms = millis(built.elapsed());
        let health = session.engine.health();
        let (live_ms, settled_ms, rebuilt) = worker_loop(&mut session);
        let bars = session.bars.len();

        // A drag along the candle axis at 60 frames a second, one bar per
        // frame, back and forth: each slice is a new layout.
        let started = Instant::now();
        let builds = session.engine.projection_builds;
        let mut frames = 0_u32;
        let mut cadence = crate::book_worker::SettledCadence::default();
        for step in 0..120_usize {
            let from = (step % 10).min(bars - 6);
            let cache_now = session.clock(1_000 + 16 * i64::try_from(step).unwrap());
            let ask = request(&session, from, from + 5, 1);
            black_box(cadence.project(&mut session.engine, &ask, cache_now, || cache_now));
            frames += 1;
        }
        let pan_total = millis(started.elapsed());
        let pan_builds = session.engine.projection_builds - builds;
        let pans = frames;
        // The same drag with no hold: every slice is built.
        let placed_before = session.engine.settled_cache.blocks.stats();
        let started = Instant::now();
        for step in 0..120_usize {
            let from = (step % 10).min(bars - 6);
            let ask = request(&session, from, from + 5, 1);
            black_box(session.engine.project(&ask, SettledAge::Due));
        }
        let unheld_pan = millis(started.elapsed()) / 120.0;
        let placed_per_pan = session
            .engine
            .settled_cache
            .blocks
            .stats()
            .since(placed_before)
            .cells_placed
            / 120;

        // A vertical drag of the live chart at 60 frames a second, inside
        // the price rows its first frame holds: the axis alone moves.
        let mut ask = request(&session, 0, bars, 1);
        black_box(session.engine.project(&ask, SettledAge::Due));
        let lives = session.engine.rebuilds.live.values().sum::<u64>();
        let started = Instant::now();
        for step in 0..60_i64 {
            let shift = (step % 30) as f64 * 2.0;
            ask.price_range = ((MID - 150) as f64 - shift, (MID + 150) as f64 - shift);
            let cache_now = session.clock(4_000 + 16 * step);
            black_box(cadence.project(&mut session.engine, &ask, cache_now, || cache_now));
        }
        let price_pan_ms = millis(started.elapsed()) / 60.0;
        let price_pan_lives = session.engine.rebuilds.live.values().sum::<u64>() - lives;

        // A drag of the tape into the past: the hold, then pan steps with
        // nothing new recorded, then pan steps with a delta before each.
        let live_request = request(&session, 0, bars, 2);
        let tape_pan = |session: &mut Session, back: i64, delta: bool| {
            if delta {
                session.delta();
            }
            session
                .engine
                .set_tape_end(Some(session.latest_ms - back * 15_000));
            let started = Instant::now();
            black_box(session.engine.project(&live_request, SettledAge::Due));
            millis(started.elapsed())
        };
        let tape_hold = tape_pan(&mut session, 1, false);
        let steps: Vec<f64> = (2..=20)
            .map(|back| tape_pan(&mut session, back, false))
            .collect();
        let tape_pan_worst = steps.iter().copied().fold(0.0, f64::max);
        let tape_pan_mean = steps.iter().sum::<f64>() / steps.len() as f64;
        let with_data: Vec<f64> = (2..=6)
            .map(|back| tape_pan(&mut session, back, true))
            .collect();
        let tape_pan_new_data = with_data.iter().sum::<f64>() / with_data.len() as f64;
        // A vertical drag over the held tape, inside the price rows.
        let started = Instant::now();
        let held_axis = live_request.price_range;
        for step in 1..=30_u32 {
            let mut ask = live_request.clone();
            let shift = f64::from(step) * 2.0;
            ask.price_range = (held_axis.0 - shift, held_axis.1 - shift);
            black_box(session.engine.project(&ask, SettledAge::Due));
        }
        let held_price_pan = millis(started.elapsed()) / 30.0;
        session.engine.set_tape_end(None);
        let (slide_busy, slide_builds) = clock_slide(&mut session);

        println!(
            "full_depth profile={} averaging={averaging} window_ms={window_ms} setup_ms={setup_ms:.0} bars={bars} clock_slide_busy_ms_per_s={slide_busy:.1} clock_slide_live_builds={slide_builds}/625 archived_runs={} active_levels={} aggressions={} live_ms={live_ms:.2} settled_ms={settled_ms:.2} settled_builds={rebuilt} candle_pan_ms_per_frame={:.2} candle_pan_builds={pan_builds}/{pans} candle_pan_unheld_ms_per_frame={unheld_pan:.2} candle_pan_cells_placed_per_frame={placed_per_pan} price_pan_ms_per_frame={price_pan_ms:.2} price_pan_live_builds={price_pan_lives}/60 tape_hold_ms={tape_hold:.2} tape_pan_ms={tape_pan_mean:.2} tape_pan_worst_ms={tape_pan_worst:.2} tape_pan_new_data_ms={tape_pan_new_data:.2} held_price_pan_ms_per_frame={held_price_pan:.2}",
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
            health.archived_runs,
            health.active_levels,
            health.aggression_count,
            pan_total / f64::from(pans),
        );
    }
}

/// The live half of a tape 14 and 30 minutes wide over a full book, every
/// chunk past its share of the cap, and over a quiet one: the first read,
/// then one per delta.
#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn a_wide_tape_past_its_cap_cost() {
    for (minutes, churn) in [(14, 7), (30, 7), (14, 0), (30, 0)] {
        let on = config(false, minutes * 60_000);
        let mut session = session_churning(minutes + 1, on, churn, None);
        // The open chunk is nearly full: a delta sweeps the most it ever does.
        session.advance(20_000);
        let bars = session.bars.len();
        let mut dropped = 0;
        let mut read = |delta: bool| {
            if delta {
                session.delta();
            }
            let mut ask = request(&session, 0, bars, 1);
            ask.price_range = ((MID - 800) as f64, (MID + 800) as f64);
            let frame = (session.engine)
                .project_timed(&ask, SettledAge::Recent, Instant::now)
                .expect("the tape projects");
            dropped = frame.projection.dropped_cells - session.engine.stats.dropped_cells;
            session.engine.stats.live_ms
        };
        let first = read(false);
        let mut passes: Vec<f32> = (0..200).map(|_| read(true)).collect();
        passes.sort_by(f32::total_cmp);
        assert!(dropped > 0 || churn == 0, "the tape is past its cap");
        println!(
            "wide_tape minutes={minutes} churn={churn} dropped={dropped} first_ms={first:.1} median_ms={:.2} p95_ms={:.2} worst_ms={:.2}",
            passes[100], passes[190], passes[199]
        );
    }
}

/// How much more a build may cost on a book churning twelve times as much
/// outside the price rows, over the same rows: a quarter, for timing noise.
const OFF_ROWS_GROWTH: f64 = 1.25;

/// The worker's settled and live builds cost what the rows hold, not what
/// the rest of the book does: the same session with twelve more changes a
/// delta outside every row costs the same per build, give or take noise.
#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn build_cost_does_not_grow_with_the_book_outside_the_rows() {
    let measured = [0, 12].map(|off_rows| {
        let mut session = session_churning(15, config(false, 15_000), off_rows, None);
        let archived = session.engine.health().archived_runs;
        let (live_ms, settled_ms, _) = worker_loop(&mut session);
        println!(
            "off_rows_changes={off_rows} archived_runs={archived} live_ms={live_ms:.2} \
             settled_ms={settled_ms:.2}"
        );
        (live_ms, settled_ms)
    });
    let [(quiet_live, quiet_settled), (deep_live, deep_settled)] = measured;
    assert!(
        deep_settled <= quiet_settled * OFF_ROWS_GROWTH,
        "settled build grew with the book outside the rows: {quiet_settled:.2} ms -> \
         {deep_settled:.2} ms"
    );
    assert!(
        deep_live <= quiet_live * OFF_ROWS_GROWTH,
        "live build grew with the book outside the rows: {quiet_live:.2} ms -> {deep_live:.2} ms"
    );
}

/// A drag along the time axis is built where it is on the very next frame,
/// never answered with an older one: the bars it exposes show at once, and
/// the frame is the one a fresh engine draws there.
#[test]
fn a_drag_builds_where_it_is_on_every_frame() {
    let mut dragged = session(4, false, 15_000);
    let bars = dragged.bars.len();
    assert!(bars >= 4, "the fixture spans several bars");
    let mut cadence = crate::book_worker::SettledCadence::default();
    let mut project = |dragged: &mut Session, from: usize, to: usize, after_ms: i64| {
        let (ask, at) = (request(dragged, from, to, 1), dragged.clock(after_ms));
        cadence.project(&mut dragged.engine, &ask, at, || at)
    };
    let first = project(&mut dragged, 0, 2, 0).expect("a frame");
    assert_eq!(first.first_bar_index, 0);
    let built = project(&mut dragged, 1, 3, 16).expect("a frame");
    assert_eq!(
        built.first_bar_index, 1,
        "built where the drag is, one frame on"
    );
    let mut fresh = session(4, false, 15_000);
    let expected = fresh
        .engine
        .project(&request(&fresh, 1, 3, 1), SettledAge::Due)
        .expect("a frame");
    assert_eq!(
        built.projection.cells, expected.projection.cells,
        "a drag frame is the frame a fresh engine draws"
    );
}

/// A request that changes nothing rebuilds nothing: the same frame comes
/// back until the history, the configuration or the request moves.
#[test]
fn an_unchanged_request_reuses_the_live_frame() {
    let mut live = session(2, false, 15_000);
    let bars = live.bars.len();
    let ask = request(&live, 0, bars, 1);
    let first = live.engine.project(&ask, SettledAge::Due).expect("a frame");
    let again = live.engine.project(&ask, SettledAge::Due).expect("a frame");
    assert!(
        Arc::ptr_eq(&first, &again),
        "nothing moved, nothing rebuilt"
    );

    live.delta();
    let moved = live.engine.project(&ask, SettledAge::Due).expect("a frame");
    assert!(!Arc::ptr_eq(&first, &moved), "a new delta is drawn");
    let mut panned = ask.clone();
    panned.lane_now_ms = panned.lane_now_ms.map(|now_ms| now_ms + 50);
    let later = live
        .engine
        .project(&panned, SettledAge::Due)
        .expect("a frame");
    assert!(!Arc::ptr_eq(&moved, &later), "a new edge is drawn");
}

/// A wheel over the tape and a divider drag are navigation, not settings: ten
/// window zooms and width changes rebuild no settled half, keep the held past
/// tape and the configuration revision, and every next frame shows the new
/// window.
#[test]
fn tape_navigation_rebuilds_no_settled_half() {
    let mut held = session(2, false, 15_000);
    let bars = held.bars.len();
    let ask = request(&held, 0, bars, 1);
    held.engine.set_tape_end(Some(held.latest_ms - 20_000));
    held.engine.project(&ask, SettledAge::Due).expect("a frame");
    assert!(held.engine.view.held.is_some(), "the tape is held");
    let (builds, revision) = (held.engine.projection_builds, held.engine.config_revision);
    let mut config = held.engine.config.clone();
    for notch in 1..=10 {
        config.zoom_lane_window(1.25);
        config.live_lane.width_share = 0.2 + 0.01 * notch as f32;
        held.engine.apply_visual_config(config.clone());
        assert!(
            held.engine.view.held.is_some(),
            "notch {notch} keeps the held tape"
        );
        let frame = held.engine.project(&ask, SettledAge::Due).expect("a frame");
        assert_eq!(
            frame.live_edge.map(|edge| edge.window_ms),
            Some(config.lane_window_ms(BAR_MS)),
            "notch {notch} draws the new window"
        );
    }
    assert_eq!(held.engine.projection_builds, builds, "no settled rebuild");
    assert_eq!(
        held.engine.config_revision, revision,
        "no configuration bump"
    );
}

/// Without volume dots the candles fold to the share of the mark budget the
/// divider leaves them, so a divider drag draws the frame a fresh engine at
/// the new width draws.
#[test]
fn a_divider_drag_without_dots_folds_the_candles_as_a_fresh_build() {
    let mut config = config(false, 15_000);
    config.volume_dots.enabled = false;
    config.max_aggression_primitives = 24;
    let mut dragged = session_with(4, config.clone());
    let ask = request(&dragged, 0, dragged.bars.len(), 1);
    let before = dragged
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    config.live_lane.width_share = 0.7;
    dragged.engine.apply_visual_config(config.clone());
    let after = dragged
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    let mut fresh = session_with(4, config);
    let expected = fresh
        .engine
        .project(&request(&fresh, 0, fresh.bars.len(), 1), SettledAge::Due)
        .expect("a frame");
    assert_ne!(
        before.projection.mark_count(),
        expected.projection.mark_count(),
        "the fixture's budget split moves with the divider"
    );
    assert_eq!(
        after.projection.mark_count(),
        expected.projection.mark_count()
    );
}

/// A one-second bar opening at `open_time` around the fixture's touch.
fn short_bar(open_time: i64) -> Bar {
    Bar {
        open_time,
        close_time: open_time + SHORT_BAR_MS - 1,
        open: Decimal::from(MID),
        high: Decimal::from(MID + TICK),
        low: Decimal::from(MID - TICK),
        close: Decimal::from(MID),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 50,
    }
}

/// Bars short enough to seal about once a second, as BTCUSDT's Tick·50.
const SHORT_BAR_MS: i64 = 1_000;

/// The request for the `visible` newest short bars, the newest forming, over
/// `half_span` either side of the touch, beside the tape.
fn short_bar_request(session: &Session, visible: i64, half_span: i64) -> ProjectionRequest {
    let newest = session.latest_ms - session.latest_ms % SHORT_BAR_MS;
    let first = newest - (visible - 1) * SHORT_BAR_MS;
    let mut closed: Vec<Bar> = (0..visible)
        .map(|index| short_bar(first + index * SHORT_BAR_MS))
        .collect();
    let partial = closed.pop();
    let mut request = native_tape_request(
        (0, u64::try_from(newest / SHORT_BAR_MS).unwrap()),
        (closed, partial),
        (session.latest_ms, SHORT_BAR_MS),
        ((MID - half_span) as f64, (MID + half_span) as f64),
    );
    request.zoom_slots = usize::try_from(visible).unwrap() + 64;
    request
}

/// Beside the tape every bar draws its summary bands. Each sealed bar's are
/// coloured and capped once, in its tile, so a stream of seals, each one a
/// settled rebuild, builds only the new bars' tiles: every bar's again was a
/// quarter second a build on a live BTCUSDT Tick·50 pane, the worker
/// saturated and the pane blinking.
#[test]
fn a_seal_beside_the_tape_builds_only_the_new_bars_tile() {
    let mut session = session(2, false, 15_000);
    let request = short_bar_request(&session, 60, 150);
    session
        .engine
        .project(&request, SettledAge::Due)
        .expect("a frame");
    let before = session.engine.heat_block_stats();
    let mut seals = 0;
    let mut newest = request.partial.as_ref().map(|bar| bar.open_time);
    for _ in 0..(3_000 / DELTA_MS) {
        session.delta();
        let request = short_bar_request(&session, 60, 150);
        let open = request.partial.as_ref().map(|bar| bar.open_time);
        seals += usize::from(open != newest);
        newest = open;
        session
            .engine
            .project(&request, SettledAge::Due)
            .expect("a frame");
        let tiles = &session
            .engine
            .last_frame
            .as_ref()
            .expect("a frame")
            .projection
            .tiles;
        assert!(
            tiles.len() >= 50,
            "the sealed bars are drawn from tiles: {}",
            tiles.len()
        );
    }
    let built = session.engine.heat_block_stats().since(before);
    assert!(seals >= 2, "the stream sealed bars: {seals}");
    assert!(
        built.tiles_built <= 2 * seals as u64,
        "{seals} seals built {} tiles: {built:?}",
        built.tiles_built
    );
}

/// Beside the tape a bar never loses a row it drew, forming, closing or
/// sealing, and once the book has passed its end no later frame recolours one
/// or adds one either, however far out the zoom.
#[test]
fn a_closed_bar_beside_the_tape_keeps_every_row_when_it_seals() {
    let fine = rows_through_the_seals(264);
    let coarse = rows_through_the_seals(2_048);
    assert!(coarse < fine, "rows a bar: {coarse} far out, {fine} close");
}

/// Projects seconds of one-second bars at a zoom of `zoom_slots`, asserting
/// that no bar loses a row and no closed one changes. Returns the rows of the fullest bar.
fn rows_through_the_seals(zoom_slots: usize) -> usize {
    let mut session = session(5, false, 15_000);
    let mut drawn: BTreeMap<i64, Vec<(Decimal, u64, u32)>> = BTreeMap::new();
    let mut held: BTreeMap<i64, Vec<u64>> = BTreeMap::new();
    let (mut sealed_after, mut blinks, mut compared, mut fullest) = (0, 0, 0, 0);
    for _ in 0..(6_000 / DELTA_MS) {
        session.delta();
        let mut request = short_bar_request(&session, 200, 150);
        request.zoom_slots = zoom_slots;
        let frame = session
            .engine
            .project(&request, SettledAge::Due)
            .expect("a frame");
        let mut rows: BTreeMap<usize, Vec<(Decimal, u64, u32)>> = BTreeMap::new();
        for cell in frame.projection.heat_cells() {
            let slot = (cell.x0 * frame.slot_count as f64).round() as usize;
            if slot <= request.closed.len() && !cell.current_book {
                let row = (
                    cell.price_bucket,
                    cell.y0.to_bits(),
                    cell.intensity.to_bits(),
                );
                rows.entry(slot).or_default().push(row);
            }
        }
        let tiles = frame.projection.tiles.len();
        let book_ms = session.engine.history.latest_book_ms().expect("a book");
        for (slot, bar) in request.closed.iter().chain(&request.partial).enumerate() {
            // A bar no update reached yet shows the last known book instead.
            if bar.open_time < book_ms {
                let now: Vec<u64> = (rows.get(&slot).into_iter().flatten())
                    .map(|(_, y0, _)| *y0)
                    .collect();
                if let Some(before) = held.insert(bar.open_time, now.clone()) {
                    let lost = before.iter().filter(|row| !now.contains(row)).count();
                    assert_eq!(lost, 0, "rows lost by bar {slot} at {zoom_slots} slots");
                }
            }
            if slot == request.closed.len() || bar.close_time >= book_ms {
                continue;
            }
            let mut now = rows.remove(&slot).unwrap_or_default();
            now.sort_unstable();
            fullest = fullest.max(now.len());
            if let Some(before) = drawn.insert(bar.open_time, now.clone()) {
                compared += 1;
                blinks += usize::from(before != now);
                sealed_after += usize::from(slot + 1 == tiles);
            }
        }
    }
    assert!(sealed_after > 2, "bars sealed: {sealed_after}");
    assert_eq!(
        blinks, 0,
        "bars that changed after closing, of {compared}, at {zoom_slots} slots"
    );
    fullest
}

/// Past the bound rows merge, and a price pan that reads its rows again after
/// a zoom too small to regroup them keeps the merged rows' height.
#[test]
fn a_pan_after_a_small_zoom_keeps_the_merged_rows_height() {
    let mut session = session(5, false, 15_000);
    let mut look = |half_span: i64, up: i64| {
        let mut request = short_bar_request(&session, 200, half_span);
        request.zoom_slots = 2_048;
        let axis = (MID + up - half_span, MID + up + half_span);
        request.price_range = (axis.0 as f64, axis.1 as f64);
        let frame = (session.engine.project(&request, SettledAge::Due)).expect("a frame");
        let read = frame.projection.price_window.expect("rows read");
        let span = (read.high - read.low).to_f64().expect("a span");
        let bands = frame.projection.tiles.iter().flat_map(|tile| &*tile.cells);
        let tallest = bands
            .map(|cell| (cell.y1 - cell.y0) * span)
            .fold(0.0, f64::max);
        (read, tallest.round())
    };
    let (opened, height) = look(640, 0);
    let (zoomed, _) = look(768, 0);
    let (panned, after) = look(768, 1_500);
    assert_eq!(opened, zoomed, "a small zoom holds the rows");
    assert_ne!(opened, panned, "the pan reads them again");
    assert!(height > 0.0, "the bars drew");
    assert_eq!(after, height, "the height of a merged row, in price");
}

/// Short bars sealing about once a second, zoomed out over a few hundred of
/// them and a wide price axis, as a BTCUSDT Tick·50 pane: the settled half's
/// cost per build and the tiles it built, while the worker's cadence runs.
#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn short_bar_seal_cost() {
    let mut session = session(15, false, 180_000);
    session.engine.view.leaves_tape_marks = true;
    for (visible, half_span) in [(300_i64, 150_i64), (300, 1_500), (600, 1_500)] {
        let mut cadence = crate::book_worker::SettledCadence::default();
        let (mut settled, mut builds, mut frames) = (0.0, 0_u64, 0_u32);
        let before = session.engine.heat_block_stats();
        let started = Instant::now();
        for _ in 0..(10_000 / DELTA_MS) {
            session.delta();
            let request = short_bar_request(&session, visible, half_span);
            let was = session.engine.projection_builds;
            let now = session.clock(0);
            black_box(cadence.project(&mut session.engine, &request, now, Instant::now));
            if session.engine.projection_builds > was {
                settled += f64::from(session.engine.stats.projection_ms);
                builds += 1;
            }
            frames += 1;
        }
        let worker_ms_per_s = millis(started.elapsed()) / 10.0;
        let work = session.engine.heat_block_stats().since(before);
        println!(
            "short_bar_seal visible={visible} half_span_ticks={} settled_ms={:.2} settled_builds={builds}/{frames} tiles_built={} cells_placed={} closed_bars_swept={} worker_ms_per_s={worker_ms_per_s:.1} dropped_cells={} causes={:?}",
            half_span / TICK,
            settled / builds.max(1) as f64,
            work.tiles_built,
            work.cells_placed,
            work.closed_bars_swept,
            session.engine.stats.dropped_cells,
            session.engine.published().rebuilds.settled,
        );
    }
}
