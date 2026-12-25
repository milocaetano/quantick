//! A drag along the candles reads each sealed bar's bands from its tile
//! ([`crate::projection::HeatTile`]): it places none, keeps the same bands
//! in every bar however far it moves, and draws what one sweep of the
//! window draws, but for the bands each bar's own cap leaves out.
use super::settled_blocks_tests::settled_against_cold;
use super::*;
use crate::projection::{HeatBlocks, HeatmapCell, project_settled_grouped};
use std::collections::{BTreeMap, BTreeSet};

use crate::{SettledProjection, VolumeDots};

/// Bars of the drag: three closed bars a slice.
const SLICE: usize = 3;

/// Eight minutes of the full-depth book with the candles' heat on, the
/// forming bar 10 to 50 seconds old, and every closed bar inside one slice
/// at least once, so each has its block: the drag only revisits them.
fn dragged_session(max_visible_cells: usize) -> Session {
    let mut config = config(false, 15_000);
    config.show_depth = true;
    config.max_visible_cells = max_visible_cells;
    let mut session = session_with(8, config);
    loop {
        let age = session.latest_ms - session.bars.last().expect("bars").open_time;
        if (10_000..50_000).contains(&age) {
            break;
        }
        session.delta();
    }
    let closed = session.bars.len() - 1;
    session
        .engine
        .project(&request(&session, 0, closed, 1), SettledAge::Due)
        .expect("a frame");
    session
}

/// The slices a drag shows, back and forth: each bar inside one was inside
/// the warm-up's window, so its block stands.
fn drag(session: &Session) -> Vec<usize> {
    let last_from = session.bars.len() - 2 - SLICE;
    assert!(last_from >= 2, "the fixture spans enough bars to drag");
    (0..=last_from).chain((0..last_from).rev()).collect()
}

fn settled(session: &mut Session, from: usize) -> Arc<SettledProjection> {
    let ask = request(session, from, from + SLICE, 1);
    session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    let cache = session.engine.settled_cache.half.as_ref().expect("a half");
    Arc::clone(&cache.settled)
}

#[test]
fn a_candle_drag_places_no_band() {
    let mut session = dragged_session(12_000);
    // The first drag colours each bar's tile at this slice width's share.
    for from in drag(&session) {
        settled(&mut session, from);
    }
    let before = session.engine.settled_cache.blocks.stats();
    let mut shown: BTreeMap<usize, Arc<Vec<HeatmapCell>>> = BTreeMap::new();
    for from in drag(&session) {
        let settled = settled(&mut session, from);
        assert_eq!(settled.tiles.len(), SLICE, "from {from}: every bar a tile");
        assert!(settled.cells.is_empty(), "from {from}: no band placed");
        for (offset, tile) in settled.tiles.iter().enumerate() {
            let kept = shown
                .entry(from + offset)
                .or_insert_with(|| Arc::clone(&tile.cells));
            assert!(
                Arc::ptr_eq(kept, &tile.cells),
                "from {from}: bar {} shares its tile",
                from + offset
            );
        }
    }
    let placed = session.engine.settled_cache.blocks.stats().since(before);
    assert_eq!(
        (
            placed.cells_placed,
            placed.tiles_built,
            placed.closed_bars_swept
        ),
        (0, 0, 0),
        "the drag placed, built and swept nothing: {placed:?}"
    );
}

/// A pan asks for windows of other widths, as the overscan snaps to its
/// block and the newest bar clamps it. Shared over the slots a window of
/// the zoom spans, each bar's cap stands and a second pan builds no tile;
/// shared over each window's own slots, a width across a power of two
/// recaps every bar.
#[test]
fn a_pan_across_window_widths_builds_no_tile() {
    for (zoom_slots, recaps) in [(8, false), (0, true)] {
        let mut session = dragged_session(12_000);
        let last_from = session.bars.len() - 2 - 5;
        let windows: Vec<_> = (0..=last_from)
            .map(|from| (from, if from % 2 == 0 { 3 } else { 5 }))
            .collect();
        let mut built = 0;
        for _ in 0..2 {
            let before = session.engine.settled_cache.blocks.stats();
            for &(from, len) in &windows {
                let ask = ProjectionRequest {
                    zoom_slots,
                    ..request(&session, from, from + len, 1)
                };
                session
                    .engine
                    .project(&ask, SettledAge::Due)
                    .expect("a frame");
            }
            built = session
                .engine
                .settled_cache
                .blocks
                .stats()
                .since(before)
                .tiles_built;
        }
        assert_eq!(
            built > 0,
            recaps,
            "zoom slots {zoom_slots}: {built} tiles built again"
        );
    }
}

/// A zoom shares the cap over more or fewer bars: each keeps the bands a
/// first look at that zoom draws.
#[test]
fn a_bar_capped_again_draws_what_a_first_look_does() {
    let mut session = dragged_session(160);
    let mut left_out = BTreeSet::new();
    for zoom_slots in [3, 9, 30, 3, 200, 9] {
        let ask = ProjectionRequest {
            zoom_slots,
            ..request(&session, 1, 1 + SLICE, 1)
        };
        let (settled, cold) = settled_against_cold(&mut session, &ask);
        let bands = |half: &SettledProjection| -> Vec<Vec<HeatmapCell>> {
            half.tiles.iter().map(|tile| tile.cells.to_vec()).collect()
        };
        // The cold look has no block yet of the slice's last bar.
        let (kept, first) = (bands(&settled), bands(&cold));
        assert!(!first.is_empty(), "zoom slots {zoom_slots}");
        assert_eq!(kept[..first.len()], first[..], "zoom slots {zoom_slots}");
        left_out.insert(settled.dropped_cells);
    }
    assert!(left_out.len() > 2, "the cap binds at each: {left_out:?}");
    let mut config = session.engine.config.clone();
    config.show_liquidity = false;
    session.engine.apply_visual_config(config);
    let ask = request(&session, 1, 1 + SLICE, 1);
    let (settled, _) = settled_against_cold(&mut session, &ask);
    assert_eq!(settled.dropped_cells, 0, "hidden heat leaves nothing out");
}

#[test]
fn each_bar_keeps_the_same_capped_bands_whatever_the_drag() {
    // Four screens of rows share 4 × 40 cells: 40 a bar of a three-bar
    // slice, which shares them as four.
    let (cap, share) = (40, 40);
    let mut session = dragged_session(cap);
    let mut fresh = dragged_session(cap);
    let mut bands: BTreeMap<usize, Vec<HeatmapCell>> = BTreeMap::new();
    for from in drag(&session) {
        let half = settled(&mut session, from);
        let again = settled(&mut fresh, from);
        assert_eq!(half, again, "from {from}: deterministic");
        assert!(half.dropped_cells > 0, "from {from}: the cap binds");
        for (offset, tile) in half.tiles.iter().enumerate() {
            assert!(tile.cells.len() <= share, "from {from}: within its share");
            let kept = bands
                .entry(from + offset)
                .or_insert_with(|| tile.cells.to_vec());
            assert_eq!(
                kept.as_slice(),
                tile.cells.as_slice(),
                "from {from}: bar {} keeps its bands",
                from + offset
            );
        }
    }
}

/// Tiles placed and joined where a bar's edge cut a band draw, to a
/// billionth of the window, the bands one sweep of it draws, colour and all,
/// with no cap binding.
#[test]
fn tiles_draw_the_bands_one_sweep_draws() {
    let mut session = dragged_session(4_000_000);
    for from in drag(&session) {
        let tiled = settled(&mut session, from);
        let swept = swept(&session, &request(&session, from, from + SLICE, 1));
        assert!(swept.tiles.is_empty(), "the reference draws no tile");
        assert!(!swept.cells.is_empty(), "from {from}: heat is drawn");
        assert_eq!(rounded(&tiled), rounded(&swept), "from {from}");
    }
}

/// A colour setting recolours every tile: after a drag, a new gamma and a
/// pinned maximum draw what one sweep of the window draws under them.
#[test]
fn a_colour_setting_recolours_every_tile() {
    let mut session = dragged_session(4_000_000);
    for from in drag(&session) {
        settled(&mut session, from);
    }
    let mut config = session.engine.config.clone();
    config.gamma *= 0.5;
    config.intensity_mode = crate::config::IntensityMode::Fixed(Decimal::from(50));
    session.engine.apply_visual_config(config);
    for from in drag(&session) {
        let tiled = settled(&mut session, from);
        let swept = swept(&session, &request(&session, from, from + SLICE, 1));
        assert_eq!(rounded(&tiled), rounded(&swept), "from {from}");
    }
}

/// The settled half `ask` draws from one sweep of its window.
fn swept(session: &Session, ask: &ProjectionRequest) -> SettledProjection {
    let engine = &session.engine;
    let rows = engine.settled_cache.rows.expect("price rows");
    let timeline = engine.timeline(ask, engine.live_edge(ask));
    let dots = ask
        .dot_zoom
        .as_ref()
        .map(|zoom| VolumeDots::resolve(zoom, &ask.closed, ask.partial.as_ref()));
    project_settled_grouped(
        &engine.history,
        &timeline,
        rows.window().expect("price rows"),
        rows.grouping_span().expect("a grouping span"),
        dots.as_ref(),
        &mut HeatBlocks::untiled(),
    )
}

/// `settled`'s bands ([`SettledProjection::bands`]), each span rounded to a
/// billionth of the window and none of no width, in one order.
pub(super) fn rounded(settled: &SettledProjection) -> Vec<(String, i64, i64)> {
    let nano = |x: f64| (x * 1e9).round() as i64;
    let mut bands: Vec<_> = settled
        .bands()
        .into_iter()
        .map(|cell| {
            let (x0, x1) = (nano(cell.x0), nano(cell.x1));
            let cell = HeatmapCell {
                x0: 0.0,
                x1: 0.0,
                ..cell
            };
            (format!("{cell:?}"), x0, x1)
        })
        .filter(|(_, x0, x1)| x1 > x0)
        .collect();
    bands.sort();
    bands
}
