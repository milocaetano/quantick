//! What a drawing paints on screen, the rectangle every popup keeps clear
//! of: the tool's content, not its anchors (#1134), and a note's words at
//! the spacing its own band's value axis gives (#1160).

use super::*;
use crate::chart::PriceScale;
use crate::text_scale::TextZoom;
use crate::{DrawingBand, TextPayload, TextSpacing, pos2};
use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::state::{ChartState, SpecSelector};
use quantick_chart_interaction::viewport::Viewport;
use quantick_engine::bar_registry::definitions::TICK;

const HISTORY_RIGHT: f32 = 400.0;
const TOTAL: usize = 20;

/// A price band over 0 … `top` on a 200 px tall pane, 400 px wide.
fn price_band(top: f64) -> Band {
    Band {
        key: DrawingBand::Price,
        rect: PxRect::from_min_max(Px::default(), pos2(HISTORY_RIGHT, 200.0)),
        scale: Some(PriceScale::from_range(0.0, top, 0.0, 200.0)),
        label: "price".into(),
        refusal: None,
    }
}

fn with_projection(test: impl FnOnce(&DrawingProjection<'_>)) {
    let spec = SpecSelector::new(TICK.of(10));
    let state = ChartState::new(TICK.of(10));
    let (viewport, indicators) = (Viewport::new(), IndicatorViews::new());
    test(&DrawingProjection {
        series: PaneSeriesRead {
            history_prefix: &[],
            state: &state,
            spec: &spec,
        },
        viewport: &viewport,
        indicators: &indicators,
    });
}

fn mark(tool: &str, points: &[ChartPoint]) -> Mark {
    let mut marks = Marks::default();
    for point in points {
        marks.place(DrawingTool::by_id(tool).expect("registered"), *point);
    }
    assert_eq!(marks.items()[0].points, points, "{tool} placed whole");
    marks.items()[0].clone()
}

/// A fixed-range profile anchors at one price and paints floor to ceiling:
/// the bounds cover the band, not the flat line its anchors span.
#[test]
fn a_profile_paints_the_whole_band_between_its_anchors() {
    with_projection(|projection| {
        let band = price_band(100.0);
        let profile = mark(
            crate::frvp::TOOL_ID,
            &[ChartPoint::at(4.0, 50.0), ChartPoint::at(9.0, 50.0)],
        );
        let scale = band.scale.as_ref().unwrap();
        let anchors = PxRect::from_points(&projection.projected_drawing_points(
            &profile,
            HISTORY_RIGHT,
            TOTAL,
            scale,
        ));
        let bounds = projection
            .painted_bounds(&profile, std::slice::from_ref(&band), HISTORY_RIGHT, TOTAL)
            .expect("a laid-out band with a scale");
        let r = DRAWING_ANCHOR_RADIUS_PX;
        assert_eq!(anchors.height(), 0.0, "both anchors sit at one price");
        assert_eq!(bounds.left(), anchors.left() - r);
        assert_eq!(bounds.right(), anchors.right() + r);
        assert_eq!(bounds.top(), band.rect.top() - r, "up to the ceiling");
        assert_eq!(bounds.bottom(), band.rect.bottom() + r, "down to the floor");
    });
}

/// A note bound at one value axis shrinks when its band's axis squeezes, at
/// the same time zoom: the spacing comes from the drawing's band scale.
#[test]
fn a_note_reads_its_spacing_from_its_band_scale() {
    with_projection(|projection| {
        let mut note = mark("text", &[ChartPoint::at(5.0, 50.0)]);
        let payload = TextPayload {
            text: "independent note".into(),
            ..Default::default()
        };
        let mut zoom = TextZoom::default();
        let wide = price_band(100.0);
        let bound = TextSpacing::at(projection.viewport.px_per_bar(), wide.scale.as_ref());
        assert!(zoom.bind(payload.size_px, bound));
        payload.zoom.set(zoom);
        note.payload = Box::new(payload);

        let at = |band: Band| {
            projection
                .painted_bounds(&note, &[band], HISTORY_RIGHT, TOTAL)
                .expect("a laid-out band with a scale")
        };
        let placed = at(wide);
        assert!(
            placed.width() > 4.0 * DRAWING_ANCHOR_RADIUS_PX,
            "the words reach past the one anchor: {placed:?}"
        );
        let squeezed = at(price_band(200.0));
        assert!(
            squeezed.width() < placed.width() && squeezed.height() < placed.height(),
            "half the px per price shrinks the note: {squeezed:?} vs {placed:?}"
        );
    });
}

/// No band to project against, or a band still warming up without a scale,
/// paints nothing a popup must avoid.
#[test]
fn a_drawing_without_a_scaled_band_has_no_bounds() {
    with_projection(|projection| {
        let line = mark(
            "trend-line",
            &[ChartPoint::at(2.0, 10.0), ChartPoint::at(6.0, 90.0)],
        );
        assert_eq!(
            projection.painted_bounds(&line, &[], HISTORY_RIGHT, TOTAL),
            None
        );
        let warming = Band {
            scale: None,
            ..price_band(100.0)
        };
        assert_eq!(
            projection.painted_bounds(&line, &[warming], HISTORY_RIGHT, TOTAL),
            None
        );
    });
}
