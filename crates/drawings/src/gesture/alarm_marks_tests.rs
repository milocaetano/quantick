//! Which drawings wear an alarm clock on a pane: the alerted ones it shows.

use super::*;
use crate::gesture::PaneSeriesRead;
use crate::{DrawingBand, DrawingTool};
use quantick_chart::geometry::PriceScale;
use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::state::{ChartState, SpecSelector};
use quantick_chart_interaction::viewport::Viewport;
use quantick_engine::bar_registry::definitions::TICK;

/// Two level lines at 100 and 110; only the first one has an alert.
fn lines() -> Marks {
    let tool = DrawingTool::by_id("horizontal-line").expect("registered");
    let mut drawings = Marks::default();
    drawings.place(tool, ChartPoint::at_time(4.5, 100.0, Some(1_004_000)));
    drawings.place(tool, ChartPoint::at_time(4.5, 110.0, Some(1_004_000)));
    drawings
}

#[test]
fn only_a_shown_drawing_with_an_alert_wears_the_clock() {
    let mut state = ChartState::new(TICK.of(1));
    for print in 0..20_u32 {
        state.ingest_live(&quantick_engine::Trade {
            agg_id: print.into(),
            timestamp_ms: 1_000_000 + i64::from(print) * 1_000,
            price: 50.into(),
            quantity: 1.into(),
            side: quantick_engine::Side::Buy,
        });
    }
    let spec = SpecSelector::new(TICK.of(1));
    let indicators = IndicatorViews::new();
    let viewport = Viewport::new();
    let projection = DrawingProjection {
        series: PaneSeriesRead {
            history_prefix: &[],
            state: &state,
            spec: &spec,
        },
        viewport: &viewport,
        indicators: &indicators,
    };
    let bands = [Band {
        key: DrawingBand::Price,
        rect: PxRect::from_min_max(Px::ZERO, crate::pos2(400.0, 200.0)),
        scale: Some(PriceScale::from_range(90.0, 120.0, 0.0, 200.0)),
        label: "price".into(),
        refusal: None,
    }];
    let on = (&bands[..], 400.0, 20);
    for (row, hidden, all_hidden, shared, own, lent) in [
        ("shown", false, false, false, 1, 0),
        ("on all charts", false, false, true, 1, 1),
        ("hidden", true, false, true, 0, 0),
        ("hide-all", false, true, true, 0, 0),
    ] {
        let mut drawings = lines();
        let alerted = drawings.items()[0].id;
        if shared {
            drawings.items_mut()[0].scope = crate::DrawingScope::AllCharts;
        }
        drawings.items_mut()[0].hidden = hidden;
        drawings.set_all_hidden(all_hidden);
        let has = |drawing: &Mark| drawing.id == alerted;
        let mine = projection.alarm_marks(&drawings, on, has).count();
        let theirs = projection.lent_alarm_marks((&drawings, None), on, has);
        assert_eq!((mine, theirs.count()), (own, lent), "{row}");
    }
}
