use super::*;

/// Market time is the only coordinate two panes agree on, so an anchor
/// without one cannot be re-expressed — and none is invented for it.
#[test]
fn an_anchor_without_a_market_time_cannot_be_shared() {
    let mut untimed = Drawings::default();
    assert!(untimed.place(tool("horizontal-line"), ChartPoint::at(1.0, 100.0)));
    assert!(
        !untimed.items()[0].shareable(),
        "an anchor past the newest bar has no instant behind it"
    );

    let mut timed = Drawings::default();
    assert!(timed.place(
        tool("horizontal-line"),
        ChartPoint::at_time(1.0, 100.0, Some(1_700_000_000_000))
    ));
    assert!(timed.items()[0].shareable());
}

/// A shared object that is switched off shows nowhere, including on the
/// other pane: one eye, one answer.
#[test]
fn hiding_a_shared_drawing_hides_it_everywhere() {
    let mut drawings = Drawings::default();
    assert!(drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(1.0, 100.0, Some(1_700_000_000_000))
    ));
    drawings.selected_mut().expect("just placed").scope = DrawingScope::AllCharts;
    assert!(drawings.items()[0].shared());
    drawings.set_hidden_at(0, true);
    assert!(!drawings.items()[0].shared());
}

/// A multi-anchor object shares only when *every* anchor can be placed:
/// half a channel on the other chart would be a lie about where it is.
#[test]
fn one_untimed_anchor_blocks_sharing_the_whole_object() {
    let mut drawings = Drawings::default();
    let rectangle = tool("rectangle");
    assert!(!drawings.place(
        rectangle,
        ChartPoint::at_time(1.0, 100.0, Some(1_700_000_000_000))
    ));
    assert!(drawings.place(rectangle, ChartPoint::at(4.0, 110.0)));
    assert!(!drawings.items()[0].shareable());
}

#[test]
fn prepending_history_shifts_completed_and_draft_bar_anchors() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(2.5, 100.0));
    drawings.place(tool("rectangle"), ChartPoint::at(4.0, 101.0));

    drawings.shift_bars(3);

    assert_eq!(drawings.items()[0].points[0].bar, 5.5);
    assert_eq!(
        drawings.draft().expect("rectangle draft").points[0].bar,
        7.0
    );
}

#[test]
fn reanchoring_puts_an_anchor_on_the_slot_its_timestamp_now_lands_on() {
    let mut drawings = Drawings::default();
    drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(6.0, 100.0, Some(1_700_000_006_000)),
    );

    drawings.reanchor(10, 5, i64::MAX, halved);

    assert_eq!(drawings.items()[0].points[0].bar, 3.0);
    assert_eq!(drawings.items()[0].points[0].price, 100.0);
    assert!(!drawings.items()[0].off_series);
}

#[test]
fn reanchoring_keeps_an_undated_anchor_past_the_end_of_the_new_series() {
    let mut drawings = Drawings::default();
    // Two bars past the newest of a ten-bar series, where the tape has
    // written nothing and there is no instant to look up.
    drawings.place(tool("horizontal-line"), ChartPoint::at(12.0, 100.0));

    drawings.reanchor(10, 5, i64::MAX, halved);

    // Still two bars past the newest, now that the newest is bar 5.
    assert_eq!(drawings.items()[0].points[0].bar, 7.0);
}

#[test]
fn reanchoring_flags_an_anchor_the_new_series_cannot_reach() {
    let mut drawings = Drawings::default();
    drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(6.0, 100.0, Some(1_700_000_006_000)),
    );

    // A symbol switch: the new instrument's series does not cover the
    // instant this mark was drawn at.
    drawings.reanchor(10, 5, i64::MAX, |_| None);

    assert!(drawings.items()[0].off_series, "the mark must say so");
    assert_eq!(
        drawings.items()[0].points[0].time_ms,
        Some(1_700_000_006_000),
        "the instant it was placed at is never rewritten"
    );
}

#[test]
fn reanchoring_travels_with_the_undo_history() {
    let mut drawings = Drawings::default();
    drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(6.0, 100.0, Some(1_700_000_006_000)),
    );
    drawings.begin_gesture();
    drawings.translate_selected(4.0, 0.0);
    drawings.commit_gesture();

    drawings.reanchor(10, 5, i64::MAX, halved);
    drawings.undo();

    // Undo must not resurrect a coordinate from the series that is gone.
    assert_eq!(drawings.items()[0].points[0].bar, 3.0);
}

/// A timeframe switch that lands on a short series parks the mark on slot
/// 0 and fades it. History arriving afterwards used to only shift it, so it
/// stayed faded, on the wrong bar, for good.
#[test]
fn history_growth_puts_an_off_series_mark_back_on_its_instant() {
    let mut drawings = Drawings::default();
    drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(6.0, 100.0, Some(1_700_000_006_000)),
    );
    drawings.begin_gesture();
    drawings.translate_selected(0.0, 1.0);
    drawings.commit_gesture();
    drawings.reanchor(10, 5, i64::MAX, |_| None);
    drawings.shift_bars(3);

    drawings.resettle_off_series(i64::MAX, halved);

    assert!(!drawings.items()[0].off_series, "the series reaches it now");
    assert_eq!(drawings.items()[0].points[0].bar, 3.0, "on its own instant");
    drawings.undo();
    assert!(!drawings.items()[0].off_series, "undo keeps the new answer");
    assert_eq!(drawings.items()[0].points[0].bar, 3.0);
}

#[test]
fn history_growth_that_still_misses_the_instant_keeps_the_fade() {
    let mut drawings = Drawings::default();
    drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(6.0, 100.0, Some(1_700_000_006_000)),
    );
    drawings.reanchor(10, 5, i64::MAX, |_| None);
    drawings.shift_bars(3);

    drawings.resettle_off_series(i64::MAX, |_| None);

    assert!(drawings.items()[0].off_series);
    assert_eq!(
        drawings.items()[0].points[0].bar,
        0.0,
        "parked on the first bar again, as a re-cut parks it"
    );
}

/// A mark the series already backs keeps the exact spot the trader put it
/// on: re-asking its instant would snap it to the bar centre on every page
/// of history.
#[test]
fn history_growth_leaves_a_mark_on_the_series_where_it_is() {
    let mut drawings = Drawings::default();
    drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(2.3, 100.0, Some(1_700_000_002_000)),
    );
    drawings.shift_bars(3);

    drawings.resettle_off_series(i64::MAX, |_| Some(9.5));

    assert!((drawings.items()[0].points[0].bar - 5.3).abs() < 1e-5);
}

/// The trader's report: a rectangle zone showing as two faded border lines.
/// A mark off this series fades, but its prices are exact, so the zone keeps
/// its fill; only a mark from another instrument gives the fill up.
#[test]
fn an_off_series_zone_fades_but_keeps_its_fill() {
    let mut drawings = Drawings::default();
    let rectangle = tool("rectangle");
    drawings.place(rectangle, ChartPoint::at(1.0, 100.0));
    drawings.place(rectangle, ChartPoint::at(3.0, 110.0));
    let mut drawing = drawings.items()[0].clone();
    drawing.style.fill_alpha = 40;

    drawing.off_series = true;
    let off_series = painted_style(&drawing);
    assert_eq!(off_series.fill_alpha, 40, "the zone keeps its fill");
    assert_eq!(off_series.color, painted_color(&drawing), "and fades");
    assert_ne!(off_series.color, drawing.style.color);

    drawing.foreign_market = true;
    assert_eq!(painted_style(&drawing).fill_alpha, 0);
}

#[test]
fn restamping_rewrites_the_instants_behind_the_anchors() {
    let mut drawings = Drawings::default();
    let rectangle = tool("rectangle");
    drawings.place(
        rectangle,
        ChartPoint::at_time(1.0, 100.0, Some(1_700_000_001_000)),
    );
    drawings.place(
        rectangle,
        ChartPoint::at_time(3.0, 110.0, Some(1_700_000_003_000)),
    );

    drawings.translate_selected(2.0, 0.0);
    drawings.restamp(0, |point| {
        point.time_ms = point.time_ms.map(|time| time + 2_000);
        point.time_projected = point.bar > 4.0;
    });

    let times: Vec<_> = drawings.items()[0]
        .points
        .iter()
        .map(|point| (point.time_ms, point.time_projected))
        .collect();
    assert_eq!(
        times,
        [
            (Some(1_700_000_003_000), false),
            (Some(1_700_000_005_000), true)
        ],
        "a moved mark carries its new instants, or its shared twin stays behind"
    );
}

/// A projected anchor time is a guess at the pace of the bars it was placed
/// on: a re-cut whose newest bar has not opened past it keeps the anchor's
/// distance past the end, as for an undated one; one that has, or a time
/// chart's clock, re-asks it by its instant.
#[test]
fn reanchoring_re_asks_a_projected_anchor_only_once_the_series_reaches_it() {
    const TIME: i64 = 1_700_000_012_000;
    for (dated_until, bar, what) in [
        (TIME - 1, 7.0, "two bars past the newest still"),
        (TIME, 6.0, "the newest bar opened at it"),
        (i64::MAX, 6.0, "a time chart's clock"),
    ] {
        let clocked = dated_until >= TIME;
        let mut drawings = Drawings::default();
        let point = ChartPoint {
            time_projected: true,
            ..ChartPoint::at_time(12.0, 100.0, Some(TIME))
        };
        drawings.place(tool("horizontal-line"), point);
        drawings.reanchor(10, 5, dated_until, halved);
        assert_eq!(drawings.items()[0].points[0].bar, bar, "{what}");

        drawings.items_mut()[0].off_series = true;
        drawings.shift_bars(1);
        drawings.resettle_off_series(dated_until, |_| Some(0.5));
        let resettled = if clocked { 0.5 } else { bar + 1.0 };
        assert_eq!(drawings.items()[0].points[0].bar, resettled, "{what}");
    }
}

/// The honesty hole a symbol switch opens, and the one `off_series`
/// cannot close: both instruments traded at the same instants, so every
/// anchor resolves onto a real bar and only the *price* is meaningless.
/// A mark left painting at full strength there reads as a level on a
/// market it was never drawn on.
#[test]
fn a_market_change_marks_every_object_as_belonging_to_the_old_one() {
    let mut drawings = Drawings::default();
    drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(6.0, 118_000.0, Some(1_700_000_006_000)),
    );

    drawings.mark_market_changed();

    assert!(drawings.items()[0].foreign_market);
    assert!(
        !drawings.items()[0].off_series,
        "the instants are still on this series - which is exactly why the \
             time-based flag cannot catch this case"
    );

    // Anything drawn after the switch is on the market now showing.
    drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(7.0, 138_000.0, Some(1_700_000_007_000)),
    );
    assert!(!drawings.items()[1].foreign_market);
}

#[test]
fn undo_cannot_restore_a_mark_that_claims_the_new_market() {
    let mut drawings = Drawings::default();
    drawings.place(
        tool("horizontal-line"),
        ChartPoint::at_time(6.0, 118_000.0, Some(1_700_000_006_000)),
    );
    drawings.begin_gesture();
    drawings.translate_selected(1.0, 0.0);
    drawings.commit_gesture();

    drawings.mark_market_changed();
    drawings.undo();

    assert!(
        drawings.items()[0].foreign_market,
        "stepping back through history must not undo the market change"
    );
}
