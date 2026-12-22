//! Which frames the screen keeps, on which bars, and what makes one go.

use std::sync::Arc;

use rust_decimal::Decimal;

use super::{Cleared, KEPT_FRAMES, KeptScreen, PaintAsk, Shows};
use crate::engine::VisibleOrderflow;
use crate::projection::{HeatTile, HeatmapProjection};
use crate::{DisplayGrouping, EffectiveGrouping};

const BAR_MS: i64 = 1_000;

/// A frame holding one tile, with no band, for each bar in `bars`, and one
/// bar not sealed after them when it reached the `newest`.
fn frame(bars: std::ops::Range<i64>, newest: bool) -> Arc<VisibleOrderflow> {
    let mut projection = HeatmapProjection::empty(
        true,
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100)),
    );
    let slots = (bars.end - bars.start) as usize + usize::from(newest);
    let slot = |at: usize| (at as f64 / slots as f64, (at + 1) as f64 / slots as f64);
    let tiles = bars.enumerate().map(|(at, bar)| HeatTile {
        slot: slot(at),
        stretch: 1.0,
        cells: Arc::default(),
        bar_ms: (bar * BAR_MS, (bar + 1) * BAR_MS),
    });
    projection.tiles = Arc::new(tiles.collect());
    Arc::new(VisibleOrderflow {
        on_newest_bar: newest,
        ..VisibleOrderflow::fixture(Arc::new(projection), slots)
    })
}

/// One paint over `bars`, the first on global slot `first_slot`.
fn paint(
    screen: &mut KeptScreen,
    (first_slot, opens): (usize, &[i64]),
    published: Option<&Arc<VisibleOrderflow>>,
) -> Option<Arc<VisibleOrderflow>> {
    let ask = PaintAsk {
        first_slot,
        opens: opens.iter().copied(),
        bucket: Decimal::ONE,
        axis: (0.0, 1.0),
    };
    screen.open_paint(ask, published)
}

fn opens(bars: std::ops::Range<i64>) -> Vec<i64> {
    bars.map(|bar| bar * BAR_MS).collect()
}

fn drawn(screen: &KeptScreen, slot: usize) -> bool {
    matches!(screen.shows(slot), Shows::Drawn(_))
}

#[test]
fn a_kept_bar_is_shown_only_on_its_own_slot() {
    // Bars 10..20 kept; global slot 100 is the first bar requested.
    let rows: [(&str, usize, Vec<i64>, bool); 5] = [
        ("its bar", 100, opens(10..14), true),
        ("its open, a longer bar", 100, vec![10_000, 15_000], false),
        ("another bar's open", 100, opens(30..34), false),
        ("before those requested", 99, opens(10..14), false),
        ("past those requested", 104, opens(10..14), false),
    ];
    for (row, slot, requested, shown) in rows {
        let mut screen = KeptScreen::default();
        paint(
            &mut screen,
            (0, &opens(10..20)),
            Some(&frame(10..20, false)),
        );
        paint(&mut screen, (100, &requested), None);
        assert_eq!(drawn(&screen, slot), shown, "{row}");
    }
}

/// Tick bars can share an open; each keeps its own slot.
#[test]
fn bars_sharing_an_open_do_not_lose_the_frame() {
    let mut built = VisibleOrderflow::clone(&frame(0..4, false));
    let mut projection = HeatmapProjection::clone(&built.projection);
    let mut tiles = projection.tiles.to_vec();
    tiles[1].bar_ms = (1_000, 1_000);
    tiles[2].bar_ms = (1_000, 3_000);
    projection.tiles = Arc::new(tiles);
    built.projection = Arc::new(projection);
    let bars = [0, 1_000, 1_000, 3_000, 4_000];
    let mut screen = KeptScreen::default();
    paint(&mut screen, (0, &bars), Some(&Arc::new(built)));
    for slot in 0..4 {
        assert!(drawn(&screen, slot), "slot {slot}");
    }
}

/// Following the market frame after frame keeps every bar it went through.
#[test]
fn a_long_follow_keeps_the_bars_it_left_behind() {
    let mut screen = KeptScreen::default();
    let bars = 4 * KEPT_FRAMES as i64;
    for newest in 10..bars {
        let shown = newest - 10..newest;
        let asked = opens(shown.start..shown.end + 1);
        paint(
            &mut screen,
            (shown.start as usize, &asked),
            Some(&frame(shown, true)),
        );
        assert!(screen.frames.len() <= KEPT_FRAMES);
    }
    paint(&mut screen, (0, &opens(0..bars)), None);
    let lost: Vec<_> = (0..bars as usize - 1)
        .filter(|&slot| !drawn(&screen, slot))
        .collect();
    assert_eq!(lost, Vec::<usize>::new(), "bars lost");
}

#[test]
fn only_a_named_reason_clears() {
    let rows = [
        (Cleared::AnotherMarket, false, false),
        // The book went, so the next frame is all there is; until it comes
        // the pane shows what it showed.
        (Cleared::DataRemoved, true, false),
    ];
    for (why, until, after) in rows {
        let mut screen = KeptScreen::default();
        let asked = opens(0..12);
        paint(&mut screen, (0, &asked), Some(&frame(0..6, false)));
        screen.clear(why);
        paint(&mut screen, (0, &asked), None);
        assert_eq!(drawn(&screen, 0), until, "{why:?}, before the next frame");
        paint(&mut screen, (0, &asked), Some(&frame(6..11, false)));
        assert_eq!(drawn(&screen, 0), after, "{why:?}, after it");
        assert!(drawn(&screen, 7), "{why:?}: the new frame");
    }
}

/// An owed frame stands in on the slots its bars have now, never on others.
#[test]
fn a_stand_in_follows_its_bars() {
    let mut screen = KeptScreen::default();
    paint(&mut screen, (0, &opens(0..5)), Some(&frame(0..4, false)));
    let shown = paint(&mut screen, (30, &opens(0..5)), None).expect("the bars stay");
    assert_eq!(shown.first_bar_index, 30, "older bars loaded in front");
    let other = paint(&mut screen, (0, &[0, 500, 1_500]), None);
    assert!(other.is_none(), "another series' bars");
}
