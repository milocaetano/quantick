//! The settled marks of a pane with no native tape, one print at a time: a
//! print after the seam settles no closed bar again, a bar that closes
//! settles itself alone where bars are independent, and nothing is settled
//! while no layer draws it.
use super::settled_blocks_tests::{inside_open_bar, settled_against, settled_against_cold};
use super::*;
use crate::SettledProjection;
use crate::projection::HeatBlocks;

/// The candles' bubbles with the tape off, as volume dots or as clusters,
/// over the book or without it.
fn trail(dots: bool, depth: bool) -> HeatmapConfig {
    let mut config = config(false, 15_000);
    config.show_depth = depth;
    config.live_lane.enabled = false;
    config.volume_dots.enabled = dots;
    config
}

/// [`request`] for bars `from..` as a pane without a native tape asks it.
fn trail_request(session: &Session, from: usize, revision: u64) -> ProjectionRequest {
    let mut ask = request(session, from, session.bars.len(), revision);
    ask.lane = session.engine.config.live_lane.enabled;
    if let Some(zoom) = &mut ask.dot_zoom {
        zoom.native_tape = false;
    }
    ask
}

/// [`settled_against_cold`], the marks drawn being those every reduction of
/// the window gives: no bar has a block to keep only the ones near a print.
fn settled_against_all(
    session: &mut Session,
    ask: &ProjectionRequest,
) -> (SettledProjection, SettledProjection) {
    let (settled, all) = settled_against(session, ask, &mut HeatBlocks::untiled());
    assert_eq!(settled.aggressions, all.aggressions);
    assert_eq!(settled.liquidity_events, all.liquidity_events);
    settled_against_cold(session, ask)
}

fn walked(session: &Session) -> u64 {
    session
        .engine
        .settled_cache
        .blocks
        .stats()
        .settled_prints_walked
}

fn print(session: &mut Session, timestamp_ms: i64, quantity: i64) {
    let trade = Trade {
        agg_id: session.agg_id,
        timestamp_ms,
        price: Decimal::from(MID),
        quantity: Decimal::from(quantity),
        side: Side::Buy,
    };
    session.agg_id += 1;
    session.engine.record_trade(&trade);
}

/// A row: its name, its settings, and whether its bars are independent, so
/// a bar that closes settles alone.
fn rows() -> [(&'static str, HeatmapConfig, bool); 6] {
    let mut regions = trail(false, false);
    regions.bubble_region_rows = 4;
    // Below what the bars hold, so the budget fold is compared too.
    regions.max_aggression_primitives = 200;
    let mut summary = trail(false, true);
    summary.bubble_candle_summary = true;
    let mut beside = summary.clone();
    beside.live_lane.enabled = true;
    beside.live_lane.native_tape = false;
    let mut no_reductions = trail(true, true);
    no_reductions.show_aligned_depletion = false;
    no_reductions.show_unattributed_reductions = false;
    [
        ("dots without the book", trail(true, false), true),
        ("dots over the book, no reductions", no_reductions, true),
        ("dots matched with reductions", trail(true, true), false),
        ("regional clusters", regions, false),
        ("candle summaries matched with reductions", summary, false),
        ("candle summaries beside a tape of prints", beside, false),
    ]
}

#[test]
fn a_print_in_the_open_bar_walks_no_settled_print() {
    for (name, config, _) in rows() {
        let mut session = session_with(4, config);
        inside_open_bar(&mut session);
        let ask = trail_request(&session, 0, 0);
        let (first, _) = settled_against_cold(&mut session, &ask);
        assert!(!first.aggressions.is_empty(), "{name}: bubbles are drawn");
        let (before, builds) = (walked(&session), session.engine.projection_builds);
        assert!(before > 0, "{name}: the first build walks the bars' prints");
        for step in 1..=20 {
            session.delta();
            let ask = trail_request(&session, 0, step);
            let (settled, cold) = settled_against_cold(&mut session, &ask);
            assert_eq!(settled, cold, "{name}: print {step}");
        }
        assert_eq!(
            session.engine.projection_builds - builds,
            20,
            "{name}: every print rebuilds the half"
        );
        assert_eq!(walked(&session), before, "{name}: no settled print walked");
    }
}

/// What settled bars may still change for: a bar closing, a print delivered
/// late into one, a block trade in the open bar while a size scale is cold,
/// a pan and prints evicted from the left edge.
#[test]
fn settled_marks_follow_what_changes_them() {
    for (name, config, alone) in rows() {
        let mut session = session_with(4, config);
        inside_open_bar(&mut session);
        let ask = trail_request(&session, 0, 0);
        settled_against_all(&mut session, &ask);

        session.advance(BAR_MS);
        inside_open_bar(&mut session);
        let before = walked(&session);
        let ask = trail_request(&session, 0, 1);
        let (settled, cold) = settled_against_all(&mut session, &ask);
        assert_eq!(settled, cold, "{name}: a bar closed");
        if alone {
            let bar = u64::try_from(BAR_MS / DELTA_MS * PRINTS_PER_DELTA).unwrap();
            let read = walked(&session) - before;
            assert!(
                read > 0 && read <= 2 * bar,
                "{name}: the closed bar settles alone, walked {read} of {bar} a bar"
            );
        }

        let late_ms = session.bars[1].open_time + 5_000;
        let drawn = settled.aggressions.clone();
        print(&mut session, late_ms, 7);
        let ask = trail_request(&session, 0, 2);
        let (settled, cold) = settled_against_all(&mut session, &ask);
        assert_eq!(settled, cold, "{name}: a late print");
        assert_ne!(
            settled.aggressions, drawn,
            "{name}: the late print is drawn"
        );

        let block_ms = session.latest_ms;
        print(&mut session, block_ms, 1_000_000);
        let ask = trail_request(&session, 0, 3);
        let (settled, cold) = settled_against_all(&mut session, &ask);
        assert_eq!(settled, cold, "{name}: a block trade in the open bar");

        for (step, from) in [(4, 1), (5, 2), (6, 0)] {
            let ask = trail_request(&session, from, step);
            let (settled, cold) = settled_against_all(&mut session, &ask);
            assert_eq!(settled, cold, "{name}: panned to bar {from}");
        }

        let mut capped = session.engine.config.clone();
        capped.max_aggressions = session.engine.history.aggression_count();
        session.engine.apply_visual_config(capped);
        let mut read = Vec::new();
        for step in 7..=10 {
            session.delta();
            let ask = trail_request(&session, 0, step);
            let before = walked(&session);
            let (settled, cold) = settled_against_all(&mut session, &ask);
            assert_eq!(settled, cold, "{name}: prints evicted, step {step}");
            read.push(walked(&session) - before);
        }
        if alone {
            assert_eq!(read[1..], [0, 0, 0], "{name}: an evicted bar is not walked");
        }
        assert!(
            session.engine.history.evicted_through_ms().is_some(),
            "{name}: the cap evicted prints"
        );
    }
}

/// Two bars that open and end in one instant share their span, and only the
/// last of them draws its prints, in every build.
#[test]
fn bars_sharing_their_span_draw_their_bubbles_once() {
    for (name, config, _) in rows() {
        let mut session = session_with(4, config);
        inside_open_bar(&mut session);
        let twin = session.bars[2].clone();
        session.bars[2].open_time += 1;
        session.bars.splice(2..2, [twin.clone(), twin]);
        for step in 0..3 {
            let ask = trail_request(&session, 0, step);
            let (settled, cold) = settled_against_cold(&mut session, &ask);
            assert_eq!(settled, cold, "{name}: build {step}");
        }
    }
}

/// Only the lane's dashed line asks for the projection, as with the tape,
/// the bubbles and the heat off: the half is not rebuilt for a print, no
/// print is settled, and the bubbles switched on are whole in the next frame.
#[test]
fn nothing_is_settled_while_no_layer_draws_it() {
    let mut config = trail(true, false);
    config.show_aggressions = false;
    config.projection_demand = true;
    let mut session = session_with(4, config);
    inside_open_bar(&mut session);
    let ask = trail_request(&session, 0, 0);
    session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    let builds = session.engine.projection_builds;
    for step in 1..=20 {
        session.delta();
        let ask = trail_request(&session, 0, step);
        let frame = session
            .engine
            .project(&ask, SettledAge::Due)
            .expect("a frame");
        let newest = session.latest_ms;
        assert!(
            (frame.projection.aggressions.iter()).any(|mark| mark.last_timestamp_ms == newest),
            "print {step} reaches the live half at once"
        );
    }
    assert_eq!(
        session.engine.projection_builds, builds,
        "no print rebuilds a half nothing draws"
    );
    assert_eq!(walked(&session), 0, "no print is settled");

    let mut shown = session.engine.config.clone();
    shown.show_aggressions = true;
    session.engine.apply_visual_config(shown);
    let ask = trail_request(&session, 0, 21);
    let (settled, cold) = settled_against_cold(&mut session, &ask);
    assert_eq!(settled, cold, "the bubbles switched on are whole");
    assert!(!settled.aggressions.is_empty(), "and drawn");
}

/// A million prints, 150 closed Tick 2000 bars on screen, one print a build:
/// what a due build of the settled half costs, and a build that keeps nothing.
#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn a_million_prints_settled_cost() {
    const TICKS: usize = 2_000;
    let mut hidden = trail(true, false);
    hidden.show_aggressions = false;
    hidden.projection_demand = true;
    let shown = rows().map(|(name, config, _)| (name, config));
    for (name, config) in [("nothing drawn", hidden)].into_iter().chain(shown) {
        let mut session = session_with(1, config);
        session.bars.clear();
        let mut in_bar = TICKS;
        let mut one = |session: &mut Session| {
            session.latest_ms += 11;
            let price = MID + session.random.below(60) * TICK - 30 * TICK;
            let trade = Trade {
                agg_id: session.agg_id,
                timestamp_ms: session.latest_ms,
                price: Decimal::from(price),
                quantity: Decimal::from(1 + session.random.below(20)),
                side: if session.random.below(2) == 0 {
                    Side::Buy
                } else {
                    Side::Sell
                },
            };
            session.agg_id += 1;
            session.engine.record_trade(&trade);
            if in_bar == TICKS {
                session.bars.push(Bar::opened_by(&trade));
                in_bar = 0;
            } else {
                session.bars.last_mut().expect("a bar").extend(&trade);
            }
            in_bar += 1;
        };
        for _ in 0..1_000_100 {
            one(&mut session);
        }
        let from = session.bars.len() - 151;
        let mut times = Vec::new();
        for step in 0..12_u64 {
            one(&mut session);
            let ask = trail_request(&session, from, step);
            let started = Instant::now();
            let now = Instant::now;
            black_box(session.engine.project_timed(&ask, SettledAge::Due, now));
            times.push((
                millis(started.elapsed()),
                f64::from(session.engine.stats.projection_ms),
            ));
        }
        let steady = |of: fn(&(f64, f64)) -> f64| {
            times[2..].iter().map(of).sum::<f64>() / (times.len() - 2) as f64
        };
        println!(
            "{name}: first {:.1} ms, then a frame {:.2} ms, its settled half {:.2} ms, \
             {} bubbles, {} prints retained",
            times[0].0,
            steady(|frame| frame.0),
            steady(|frame| frame.1),
            session.engine.stats.aggressions,
            session.engine.history.aggression_count()
        );
    }
}
