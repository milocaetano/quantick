//! Which bar a kept tile is painted on, and which tiles the backdrop keeps.

use std::sync::Arc;

use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::projection::HeatTile;
use quantick_orderflow::{DisplayGrouping, EffectiveGrouping, HeatmapProjection};
use rust_decimal::Decimal;

use super::{BACKDROP_TILES, HeatBackdrop};

const BAR_MS: i64 = 1_000;

/// A frame holding one tile, with no band, for each bar open in `opens`,
/// each sealed at the next bar's open.
fn frame(opens: impl IntoIterator<Item = i64>) -> Arc<VisibleOrderflow> {
    let mut projection = HeatmapProjection::empty(
        true,
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100)),
    );
    let tiles: Vec<_> = opens
        .into_iter()
        .map(|open| HeatTile {
            slot: (0.0, 1.0),
            stretch: 1.0,
            cells: Arc::default(),
            bar_ms: (open, open + BAR_MS),
        })
        .collect();
    let slots = tiles.len();
    projection.tiles = Arc::new(tiles);
    Arc::new(VisibleOrderflow {
        on_newest_bar: false,
        ..VisibleOrderflow::fixture(Arc::new(projection), slots)
    })
}

fn opens(bars: std::ops::Range<i64>) -> impl Iterator<Item = i64> {
    bars.map(|bar| bar * BAR_MS)
}

#[test]
fn a_kept_tile_is_painted_only_on_its_own_bar() {
    // Bars 10..20 kept; global slot 100 is bar 10 as requested below.
    let rows: [(&str, usize, Vec<i64>, bool); 6] = [
        (
            "its bar, the next bar after it",
            100,
            opens(10..14).collect(),
            true,
        ),
        (
            "the newest bar requested, with no next",
            103,
            opens(10..14).collect(),
            false,
        ),
        ("its open, a longer bar", 100, vec![10_000, 15_000], false),
        ("another bar's open", 100, opens(30..34).collect(), false),
        (
            "a slot before those requested",
            99,
            opens(10..14).collect(),
            false,
        ),
        (
            "a slot past those requested",
            104,
            opens(10..14).collect(),
            false,
        ),
    ];
    for (row, slot, requested, held) in rows {
        let mut backdrop = HeatBackdrop::default();
        backdrop.keep(&frame(opens(10..20)));
        backdrop.note_bars(100, requested);
        assert_eq!(backdrop.holds(slot), held, "{row}");
    }
}

#[test]
fn past_its_limit_the_backdrop_forgets_the_bars_farthest_from_those_requested() {
    let mut backdrop = HeatBackdrop::default();
    let limit = BACKDROP_TILES as i64;
    backdrop.note_bars(0, opens(limit..limit + 8));
    backdrop.keep(&frame(opens(0..limit + 8)));
    // The newest bars requested stay; the oldest kept went.
    assert!(backdrop.holds(0), "a requested bar stays");
    backdrop.note_bars(0, opens(0..2));
    assert!(!backdrop.holds(0), "the farthest bar went");
    backdrop.note_bars(0, opens(8..10));
    assert!(backdrop.holds(0), "the nearest of the rest stayed");
}

#[test]
fn a_frame_painted_again_is_kept_once_and_a_clear_forgets_it() {
    let frame = frame(opens(0..4));
    let mut backdrop = HeatBackdrop::default();
    backdrop.note_bars(0, opens(0..4));
    backdrop.keep(&frame);
    backdrop.clear();
    assert!(!backdrop.holds(0), "a clear forgets every tile");
    backdrop.keep(&frame);
    assert!(backdrop.holds(0), "the frame is kept again after a clear");
}
