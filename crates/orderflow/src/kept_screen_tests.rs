//! Which frames the screen keeps, on which bars, and what makes one go.

use std::sync::Arc;

use rust_decimal::Decimal;

use super::{Cleared, KEPT_FRAMES, KeptScreen, PaintAsk, Shows};
use crate::config::theme::OrderflowRenderStyle;
use crate::engine::VisibleOrderflow;
use crate::heat_profile::HeatColours;
use crate::projection::{HeatTile, HeatmapProjection};
use crate::{DisplayGrouping, EffectiveGrouping, GapPrimitive, HeatmapCell, RestingSide};

const BAR_MS: i64 = 1_000;

/// A frame holding one tile, with one band, for each bar in `bars`, and one
/// bar not sealed after them when it reached the `newest`.
fn frame(bars: std::ops::Range<i64>, newest: bool) -> Arc<VisibleOrderflow> {
    let mut projection = HeatmapProjection::empty(
        true,
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100)),
    );
    let slots = (bars.end - bars.start) as usize + usize::from(newest);
    let slot = |at: usize| (at as f64 / slots as f64, (at + 1) as f64 / slots as f64);
    let tiles = bars.clone().enumerate().map(|(at, _)| HeatTile {
        slot: slot(at),
        stretch: 1.0,
        summary: false,
        cells: Arc::new(vec![band()]),
    });
    projection.tiles = Arc::new(tiles.collect());
    Arc::new(VisibleOrderflow {
        on_newest_bar: newest,
        opens: opens(bars.start..bars.end + i64::from(newest)).into(),
        ..VisibleOrderflow::fixture(Arc::new(projection), slots)
    })
}

fn band() -> HeatmapCell {
    HeatmapCell {
        generation: 0,
        side: RestingSide::Bid,
        price_bucket: Decimal::ONE,
        quantity: Decimal::ONE,
        x0: 0.0,
        x1: 1.0,
        y0: 0.2,
        y1: 0.3,
        intensity: 0.5,
        alpha: 0.5,
        carried: false,
        time_averaged: false,
        current_book: false,
        lead_span: None,
    }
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
    built.opens = [0, 1_000, 1_000, 3_000].into();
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
    // Bars half as long, one of them past the frame: each has the book of its
    // time, faint, until the worker reads them.
    let shorter: Vec<i64> = (0..10).map(|bar| bar * BAR_MS / 2).collect();
    for published in [None, Some(frame(0..4, false))] {
        let other = paint(&mut screen, (0, &shorter), published.as_ref()).expect("a frame");
        assert!(
            other.projection.tiles.is_empty(),
            "no bar on another's slot"
        );
        assert_eq!(other.first_bar_index, 10, "nor under one");
        for slot in 0..6 {
            assert!(
                matches!(screen.shows(slot), Shows::Carried(_)),
                "slot {slot}"
            );
        }
    }
}

/// Bars cut another way share one where the session broke: the frame is
/// still of other bars.
#[test]
fn one_shared_bar_does_not_name_a_frame_of_other_bars() {
    let mut built = VisibleOrderflow::clone(&frame(0..7, false));
    built.opens = [0, 1, 2, 3, 10, 11, 12].into();
    let mut screen = KeptScreen::default();
    let shown = paint(&mut screen, (0, &[0, 2, 3, 10, 12]), Some(&Arc::new(built)));
    let shown = shown.expect("a frame");
    assert!(shown.projection.tiles.is_empty(), "a bar on another's slot");
    assert!((0..5).all(|slot| !drawn(&screen, slot)));
}

/// A pane that draws no book names its bars all the same.
#[test]
fn bars_with_no_book_keep_their_place_whichever_is_requested() {
    let mut screen = KeptScreen::default();
    let mut built = VisibleOrderflow::clone(&frame(0..10, false));
    Arc::make_mut(&mut built.projection).tiles = Arc::default();
    paint(&mut screen, (0, &opens(0..10)), Some(&Arc::new(built)));
    paint(&mut screen, (4, &opens(4..14)), None);
    for slot in 4..10 {
        assert!(drawn(&screen, slot), "slot {slot}");
    }
}

/// The book carried over bars not read yet is never one the feed had lost.
#[test]
fn a_book_lost_at_the_edge_is_not_carried_past_it() {
    // The gap's bars, of the 5 the frame holds, and whether it is the newest.
    let rows = [
        ("no gap", None, true, true),
        ("lost before it", Some((0.5, 2.0)), true, true),
        ("lost at the newest", Some((4.5, 5.0)), true, false),
        ("lost at the last bar's end", Some((3.5, 5.0)), false, false),
    ];
    for (row, gap, newest, carried) in rows {
        let mut built = VisibleOrderflow::clone(&frame(0..5 - i64::from(newest), newest));
        let projection = Arc::make_mut(&mut built.projection);
        let gap = gap.map(|(x0, x1): (f64, f64)| GapPrimitive {
            from_generation: None,
            to_generation: None,
            x0: x0 / 5.0,
            x1: x1 / 5.0,
            reason: "test".to_owned(),
            lead_span: None,
        });
        projection.gaps = Arc::new(gap.into_iter().collect());
        let mut screen = KeptScreen::default();
        paint(&mut screen, (0, &opens(0..8)), Some(&Arc::new(built)));
        let Shows::Carried(next) = screen.shows(6) else {
            panic!("{row}: bar 6 was never drawn");
        };
        assert_eq!(!next.bands().is_empty(), carried, "{row}");
    }
}

/// A colour switch hands each bar over: the same bands in other colours fade
/// out in the colours they were drawn in, and no bar goes blank.
#[test]
fn a_colour_switch_fades_each_bar_in_its_own_colours() {
    let dressed = |colours: HeatColours| {
        let frame = frame(0..4, false);
        let mut projection = (*frame.projection).clone();
        projection.heat_profile = Some(colours.profile());
        Arc::new(VisibleOrderflow {
            projection: Arc::new(projection),
            ..(*frame).clone()
        })
    };
    let (was, now) = (dressed(HeatColours::Bluish), dressed(HeatColours::Classic));
    let bars = opens(0..4);
    let mut screen = KeptScreen::default();
    paint(&mut screen, (0, &bars), Some(&was));
    paint(&mut screen, (0, &bars), Some(&now));
    let style = OrderflowRenderStyle::default();
    for slot in 0..4 {
        let old = screen.fading_at(slot).expect("the old colours fade").old;
        assert_eq!(
            old.painting(&style).heat_profile,
            HeatColours::Bluish.profile()
        );
        let Shows::Drawn(new) = screen.shows(slot) else {
            panic!("bar {slot} went blank");
        };
        assert_eq!(
            new.painting(&style).heat_profile,
            HeatColours::Classic.profile()
        );
    }
}

/// While a read is on its way, no bar that ended before the book kept shows a
/// carried one; the heat a bar was drawn with stays.
#[test]
fn a_bar_older_than_the_book_shows_none_carried() {
    let bars = opens(0..9);
    let from = |bar: usize, frame: Arc<VisibleOrderflow>| {
        Arc::new(VisibleOrderflow {
            book_from_ms: Some(bars[bar]),
            ..VisibleOrderflow::clone(&frame)
        })
    };
    let mut screen = KeptScreen::default();
    paint(&mut screen, (0, &bars), Some(&frame(0..2, false)));
    paint(&mut screen, (0, &bars), Some(&from(4, frame(7..8, true))));
    let shown: String = (0..9)
        .map(|slot| match screen.shows(slot) {
            Shows::Drawn(_) => 'd',
            Shows::Carried(_) => 'c',
            Shows::NotYetRead => 'n',
            Shows::NoBook => '-',
        })
        .collect();
    assert_eq!(shown, "dd--cccdd");
}

/// Bars cut anew take the book of their time, and none before it begins.
#[test]
fn bars_cut_anew_before_the_book_show_none_carried() {
    let wide = [0, 4_000, 8_000];
    let mut built = VisibleOrderflow::clone(&frame(0..3, false));
    built.opens = wide.into();
    built.book_from_ms = Some(2_000);
    let mut screen = KeptScreen::default();
    paint(&mut screen, (0, &wide), Some(&Arc::new(built)));
    paint(&mut screen, (0, &opens(0..9)), None);
    for slot in 0..2 {
        assert!(matches!(screen.shows(slot), Shows::NoBook), "slot {slot}");
    }
    assert!(matches!(screen.shows(2), Shows::Carried(_)));
}

/// While the bars beside it are read one by one, a bar keeps the book that
/// first stood in for it, and changes once: to its own.
#[test]
fn a_bar_not_read_yet_changes_once() {
    let bars = opens(0..9);
    let wide = [0, 4_000, 8_000];
    for before in [None, Some(&wide[..])] {
        let mut screen = KeptScreen::default();
        if let Some(cut) = before {
            let mut built = VisibleOrderflow::clone(&frame(0..3, false));
            built.opens = cut.into();
            paint(&mut screen, (0, cut), Some(&Arc::new(built)));
            paint(&mut screen, (0, &bars), None);
        }
        paint(&mut screen, (0, &bars), Some(&frame(7..8, true)));
        for first in (0..7).rev() {
            let stood: Vec<_> = (0..first as usize)
                .map(|slot| stands(&screen, slot))
                .collect();
            assert!(stood.iter().all(Option::is_some), "{before:?}: a blank bar");
            paint(&mut screen, (0, &bars), Some(&frame(first..8, true)));
            for (slot, stood) in stood.into_iter().enumerate() {
                assert_eq!(stands(&screen, slot), stood, "{before:?}: slot {slot}");
            }
            assert!(drawn(&screen, first as usize));
        }
    }
}

/// Which frame's book stands in for the bar on `slot`.
fn stands(screen: &KeptScreen, slot: usize) -> Option<(*const VisibleOrderflow, usize)> {
    match screen.shows(slot) {
        Shows::Carried(picture) => Some((Arc::as_ptr(&picture.frame), picture.index)),
        _ => None,
    }
}
