//! The tape's own newest frame, beside the trail's.
use std::sync::Arc;

use rust_decimal::Decimal;

use super::*;
use crate::kept_screen::PaintAsk;
use crate::projection::HeatmapProjection;
use crate::{DisplayGrouping, EffectiveGrouping};

/// A frame over the bars that open at `opens`, built from slot zero.
fn frame(opens: &[i64]) -> Arc<VisibleOrderflow> {
    let grouping =
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100));
    let projection = Arc::new(HeatmapProjection::empty(true, grouping));
    Arc::new(VisibleOrderflow {
        opens: opens.into(),
        ..VisibleOrderflow::fixture(projection, opens.len())
    })
}

/// One paint of both memories over `opens`, the first on `first_slot`.
fn paint(
    (trail, tape): (&mut KeptScreen, &mut KeptTape),
    (first_slot, opens): (usize, &[i64]),
    [candles, own]: [Option<&Arc<VisibleOrderflow>>; 2],
) -> [Option<Arc<VisibleOrderflow>>; 2] {
    let ask = PaintAsk {
        first_slot,
        opens: opens.iter().copied(),
        bucket: Decimal::ONE,
        axis: (0.0, 1.0),
    };
    let candles = trail.open_paint(ask, candles);
    [candles, tape.open_paint(trail, own)]
}

const BARS: [i64; 4] = [0, 1_000, 2_000, 3_000];

#[test]
fn one_frame_for_both_is_the_trails_answer_published_or_owed() {
    let (mut trail, mut tape) = (KeptScreen::default(), KeptTape::default());
    let both = frame(&BARS);
    for published in [Some(&both), None, Some(&both)] {
        let [candles, own] = paint((&mut trail, &mut tape), (0, &BARS), [published; 2]);
        assert!(candles.is_some() && own.is_none(), "one answer serves both");
    }
}

/// Each side's stand-in is cut from its own newest frame, on the bars asked
/// for now, whichever of the two the worker owes.
#[test]
fn a_frame_owed_is_stood_in_for_by_that_sides_own() {
    let (mut trail, mut tape) = (KeptScreen::default(), KeptTape::default());
    let (candles, own) = (frame(&BARS), frame(&BARS[1..]));
    let both = [Some(&candles), Some(&own)];
    let shown = paint((&mut trail, &mut tape), (10, &BARS), both);
    let first = |shown: &[Option<Arc<VisibleOrderflow>>; 2]| {
        (shown.each_ref()).map(|shown| shown.as_ref().map(|shown| shown.first_bar_index))
    };
    assert_eq!(first(&shown), [Some(10), Some(11)], "each on its own bars");

    let shown = paint((&mut trail, &mut tape), (20, &BARS), [None, None]);
    assert_eq!(
        first(&shown),
        [Some(20), Some(21)],
        "and while both are owed"
    );
    let slots = |shown: &Option<Arc<VisibleOrderflow>>| shown.as_ref().unwrap().slot_count;
    assert_eq!((slots(&shown[0]), slots(&shown[1])), (4, 3));

    let newer = frame(&BARS);
    let shown = paint((&mut trail, &mut tape), (20, &BARS), [Some(&newer), None]);
    assert_eq!(
        slots(&shown[1]),
        3,
        "a newer trail never stands for the tape"
    );
}

/// A stand-in is cut once, not at every paint.
#[test]
fn a_stand_in_is_cut_once() {
    let (mut trail, mut tape) = (KeptScreen::default(), KeptTape::default());
    let both = [frame(&BARS), frame(&BARS)];
    paint(
        (&mut trail, &mut tape),
        (0, &BARS),
        both.each_ref().map(Some),
    );
    let mut owed = || paint((&mut trail, &mut tape), (0, &BARS), [None, None])[1].clone();
    let (first, second) = (owed().unwrap(), owed().unwrap());
    assert!(Arc::ptr_eq(&first, &second));
}
