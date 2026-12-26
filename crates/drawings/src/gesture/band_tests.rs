//! Which band a mark belongs to: a value mark to its own, a time-only mark
//! to every band as one object, a parked mark to none, and a pick never
//! crosses from one band to another.

use super::*;
use crate::gesture::{DrawingProjection, PaneSeriesRead};
use crate::{ChartPoint, DRAWING_TOOLS};
use quantick_chart::indicator_session::IndicatorEvent;
use quantick_chart::state::{ChartState, SpecSelector};
use quantick_chart_interaction::viewport::Viewport;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_indicators::{Indicator, native::Cvd};

type Marks = crate::Drawings<crate::DrawingTool>;

fn tool(id: &str) -> crate::DrawingTool {
    DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == id)
        .unwrap_or_else(|| panic!("the {id} tool is registered"))
}

fn cvd() -> DrawingBand {
    DrawingBand::Indicator(PaneKey {
        kind: "native.cvd".into(),
        ordinal: 0,
    })
}

/// The price band on top and a CVD band under it, both over -10 … 10, so one
/// value sits at the same height inside either band.
fn price_and_cvd() -> [Band; 2] {
    let band = |key: DrawingBand, top: f32| Band {
        key,
        rect: PxRect::from_min_max(crate::pos2(0.0, top), crate::pos2(400.0, top + 200.0)),
        scale: Some(PriceScale::from_range(-10.0, 10.0, top, top + 200.0)),
        label: "band".into(),
        refusal: None,
    };
    [band(DrawingBand::Price, 0.0), band(cvd(), 200.0)]
}

/// A vertical line marks an instant: placed while pointing at the CVD band,
/// it is still one object, owned by no band and painted through all of them.
#[test]
fn a_time_only_mark_is_one_object_every_band_paints() {
    let bands = price_and_cvd();
    let mut marks = Marks::default();
    marks.place_on(tool("vertical-line"), &cvd(), ChartPoint::at(1.0, 0.0));
    assert_eq!(marks.items().len(), 1, "one object, not one per band");
    assert_eq!(marks.items()[0].band, DrawingBand::AllBands);
    for band in &bands {
        assert!(drawing_in_band(&marks.items()[0], band));
    }
}

/// A mark whose indicator is off the chart is parked: kept, but no band on
/// screen owns it, and it never falls back onto the price band.
#[test]
fn a_parked_mark_belongs_to_no_band_on_screen() {
    let [price, _] = price_and_cvd();
    let mut marks = Marks::default();
    marks.place_on(tool("horizontal-line"), &cvd(), ChartPoint::at(1.0, 0.0));
    let carved = [price];
    assert!(band_of(&carved, &marks.items()[0]).is_none());
    assert!(!drawing_in_band(&marks.items()[0], &carved[0]));
}

/// A CVD level and a price level can be one pixel apart and mean unrelated
/// things. The level below is asked for at the very pixel it would paint at
/// on the price band, so only the band rule can rule it out there.
#[test]
fn a_pick_never_crosses_bands() {
    let [price, cvd_band] = price_and_cvd();
    let mut marks = Marks::default();
    marks.place_on(tool("horizontal-line"), &cvd(), ChartPoint::at(1.0, 0.0));
    let at_zero = |band: &Band| crate::pos2(200.0, band.scale.as_ref().unwrap().y(0.0));
    on_an_empty_pane(|projection| {
        assert_eq!(
            projection.drawing_at(&marks, at_zero(&cvd_band), &cvd_band, 400.0, 3),
            Some(0),
            "found on its own band"
        );
        assert_eq!(
            projection.drawing_at(&marks, at_zero(&price), &price, 400.0, 3),
            None,
            "a CVD level is not a price level"
        );
    });
}

/// `run` against the projection of a pane with no bars and no indicators:
/// the band and axis rules need nothing more.
fn on_an_empty_pane<R>(run: impl FnOnce(&DrawingProjection<'_>) -> R) -> R {
    let state = ChartState::new(TICK.of(10));
    let spec = SpecSelector::new(TICK.of(10));
    let (viewport, indicators) = (Viewport::new(), IndicatorViews::new());
    run(&DrawingProjection {
        series: PaneSeriesRead {
            history_prefix: &[],
            state: &state,
            spec: &spec,
        },
        viewport: &viewport,
        indicators: &indicators,
    })
}

/// A price axis 400 px tall over 100 … 200.
fn price_axis() -> PriceScale {
    PriceScale::from_range(100.0, 200.0, 0.0, 400.0)
}

/// Every height `marks` declares on the price axis this frame.
fn axis_heights(marks: &Marks, scale: &PriceScale) -> Vec<f32> {
    let chart = PxRect::from_min_max(crate::pos2(0.0, 0.0), crate::pos2(400.0, 400.0));
    on_an_empty_pane(|projection| {
        let mut heights = Vec::new();
        projection.axis_levels(marks, chart, (400.0, 200), scale, &mut |_, y| {
            heights.push(y);
        });
        heights
    })
}

/// How exact a tag can be: a declared level is a screen `y`, so its price
/// has been through an f32 pixel and back. A tenth of a pixel's worth of
/// price is far inside that and far outside f32 noise.
fn a_tenth_of_a_pixel() -> f64 {
    let (lo, hi) = price_axis().range();
    (hi - lo) / 400.0 / 10.0
}

/// The tag is the object, said on the axis — so it sits at the object's own
/// price, moves when the object moves, and goes when the objects go.
#[test]
fn an_axis_tag_follows_its_object_and_leaves_with_it() {
    let scale = price_axis();
    let mut marks = Marks::default();
    assert!(marks.place(tool("horizontal-line"), ChartPoint::at(100.0, 150.0)));

    let before = axis_heights(&marks, &scale);
    assert_eq!(before.len(), 1, "one tag per level: {before:?}");
    assert!(
        (scale.price_at(before[0]) - 150.0).abs() < a_tenth_of_a_pixel(),
        "the tag reads the level's own price, got {}",
        scale.price_at(before[0])
    );
    assert!(
        (before[0] - scale.y(150.0)).abs() < 1e-3,
        "and sits where the axis puts that price"
    );

    marks.select(Some(0));
    marks.begin_gesture();
    // Down the axis by a tenth of the visible range.
    marks.translate_selected(0.0, -10.0);
    marks.commit_gesture();
    let after = axis_heights(&marks, &scale);
    assert_eq!(after.len(), 1);
    assert!(
        (scale.price_at(after[0]) - 140.0).abs() < a_tenth_of_a_pixel(),
        "the tag went with the line, to {}",
        scale.price_at(after[0])
    );

    // Hiding the objects hides what the axis says about them: a gutter
    // still marked at a level whose line is gone would be the chart
    // claiming something it is not drawing.
    marks.set_all_hidden(true);
    assert!(
        axis_heights(&marks, &scale).is_empty(),
        "no objects on the chart, no levels on the axis"
    );
}

/// A level on an indicator pane is a value on *that* pane's axis. Writing
/// it on the price gutter would put a CVD reading where a price goes.
#[test]
fn a_level_drawn_on_an_indicator_band_never_reaches_the_price_axis() {
    let scale = price_axis();
    let mut marks = Marks::default();
    assert!(marks.place_on(tool("horizontal-line"), &cvd(), ChartPoint::at(1.0, 20.0)));
    assert!(
        axis_heights(&marks, &scale).is_empty(),
        "the price axis says nothing about another pane's units"
    );
    assert!(marks.place(tool("horizontal-line"), ChartPoint::at(1.0, 150.0)));
    assert_eq!(
        axis_heights(&marks, &scale).len(),
        1,
        "while a price level beside it is still told"
    );
}

/// On a band the magnet snaps to the pane's own numbers — and to zero,
/// which is the most-drawn level on a signed series.
#[test]
fn the_band_magnet_takes_the_panes_own_values_and_zero() {
    let mut views = IndicatorViews::new();
    let slot = views.allocate_slot("native.cvd");
    views.apply(IndicatorEvent::Rebuilt {
        slot,
        descriptor: Cvd::default().descriptor().clone(),
        columns: vec![vec![40.0], vec![-15.0]],
        rows: 1,
        bar_paint: Vec::new(),
        inputs: Vec::new(),
        stale: None,
    });
    let view = &views.all()[0];
    let scale = PriceScale::from_range(-100.0, 100.0, 0.0, 200.0);
    let reach = crate::gesture::MAGNET_REACH_PX;
    assert_eq!(
        magnet_value_of(view, 0, scale.y(40.0) + 2.0, &scale, reach),
        Some(40.0),
        "the plotted value nearest the pointer"
    );
    assert_eq!(
        magnet_value_of(view, 0, scale.y(0.0) - 1.0, &scale, reach),
        Some(0.0),
        "zero is always a candidate"
    );
    assert_eq!(
        magnet_value_of(view, 0, scale.y(80.0), &scale, reach),
        None,
        "out of reach snaps nothing, so a free diagonal stays free"
    );
}
