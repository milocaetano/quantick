//! What a band's own pass paints and what it tells the store: visibility,
//! hide-all, the draft's band, and the note display it reports.

use super::*;
use crate::gesture::PaneSeriesRead;
use crate::{DrawingTool, PaneKey, PxRect, UNMEASURED};
use quantick_chart::geometry::PriceScale;
use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::state::{ChartState, SpecSelector};
use quantick_chart_interaction::viewport::Viewport;
use quantick_engine::bar_registry::definitions::TICK;

const HISTORY_RIGHT: f32 = 400.0;
const TOTAL: usize = 100;

/// `test` on a projection whose viewport shows `px_per_bar` a bar. The pass
/// reads only the viewport: the series is empty.
fn with_projection(px_per_bar: f32, test: impl FnOnce(&DrawingProjection<'_>)) {
    let state = ChartState::new(TICK.of(50));
    let spec = SpecSelector::new(TICK.of(50));
    let indicators = IndicatorViews::new();
    let mut viewport = Viewport::new();
    viewport.set_px_per_bar(px_per_bar);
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

/// A 390 × 200 px band from 90 to 120 under `key`.
fn band(key: DrawingBand) -> Band {
    Band {
        key,
        rect: PxRect::from_min_max(crate::pos2(10.0, 20.0), crate::pos2(400.0, 220.0)),
        scale: Some(PriceScale::from_range(90.0, 120.0, 20.0, 220.0)),
        label: "price".into(),
        refusal: None,
    }
}

fn cvd() -> DrawingBand {
    DrawingBand::Indicator(PaneKey {
        kind: "cvd".into(),
        ordinal: 0,
    })
}

/// How many objects `pass` hands to the painter, and how many with a caret.
fn painted(
    projection: &DrawingProjection<'_>,
    source: SharedSource<'_>,
    band: &Band,
    pass: DrawPass,
) -> (usize, usize) {
    let (mut objects, mut carets) = (0, 0);
    projection.band_scenes(
        source,
        (band, 0),
        pass,
        (HISTORY_RIGHT, TOTAL),
        (
            &UNMEASURED,
            quantick_appearance::ResolvedTheme::bundled_dark(),
        ),
        &mut |_, caret| {
            objects += 1;
            carets += usize::from(caret.is_some());
        },
    );
    (objects, carets)
}

fn own(drawings: &Marks, content_editing: Option<usize>) -> SharedSource<'_> {
    SharedSource {
        drawings,
        content_editing,
    }
}

#[test]
fn a_band_pass_reports_only_a_displayed_note_to_its_store() {
    let mut drawings = Marks::default();
    drawings.place_on(
        DrawingTool::by_id("text").unwrap(),
        &cvd(),
        ChartPoint::at(95.0, 102.0),
    );
    let revision = drawings.revision();
    let mut on_cvd = band(cvd());
    with_projection(10.0, |projection| {
        // Not this band's note, a band with no scale yet, the body-only
        // pass, and a note whose words the editor holds: nothing displayed.
        painted(
            projection,
            own(&drawings, None),
            &band(DrawingBand::Price),
            DrawPass::OverCandles,
        );
        let scale = on_cvd.scale.take();
        painted(
            projection,
            own(&drawings, None),
            &on_cvd,
            DrawPass::OverCandles,
        );
        on_cvd.scale = scale;
        painted(
            projection,
            own(&drawings, None),
            &on_cvd,
            DrawPass::UnderCandles,
        );
        painted(
            projection,
            own(&drawings, Some(0)),
            &on_cvd,
            DrawPass::OverCandles,
        );
    });
    assert_eq!(drawings.revision(), revision);
    with_projection(20.0, |projection| {
        painted(
            projection,
            own(&drawings, None),
            &on_cvd,
            DrawPass::OverCandles,
        );
    });
    assert_eq!(drawings.revision(), revision + 1);
}

#[test]
fn only_the_over_pass_hands_each_object_its_caret() {
    let mut drawings = Marks::default();
    let rectangle = DrawingTool::by_id("rectangle").unwrap();
    drawings.place(rectangle, ChartPoint::at(90.0, 100.0));
    drawings.place(rectangle, ChartPoint::at(95.0, 110.0));
    let price = band(DrawingBand::Price);
    with_projection(10.0, |projection| {
        let under = painted(
            projection,
            own(&drawings, None),
            &price,
            DrawPass::UnderCandles,
        );
        let over = painted(
            projection,
            own(&drawings, None),
            &price,
            DrawPass::OverCandles,
        );
        assert_eq!((under, over), ((1, 0), (1, 1)));
    });
}

/// Hidden geometry and hide-all keep an object off the band; hide-all and
/// another band keep the rubber band off it too.
#[test]
fn hidden_geometry_hide_all_and_the_band_gate_objects_and_the_draft() {
    let rows = [
        ("shown", false, false, DrawingBand::Price, 1, true),
        ("hidden object", true, false, DrawingBand::Price, 0, true),
        ("hide-all", false, true, DrawingBand::Price, 0, false),
        ("other band", false, false, cvd(), 0, false),
    ];
    for (label, hidden, all_hidden, key, objects, draft) in rows {
        let mut drawings = Marks::default();
        let rectangle = DrawingTool::by_id("rectangle").unwrap();
        drawings.place(rectangle, ChartPoint::at(90.0, 100.0));
        drawings.place(rectangle, ChartPoint::at(95.0, 110.0));
        drawings.items_mut()[0].hidden = hidden;
        drawings.place(rectangle, ChartPoint::at(92.0, 102.0));
        drawings.set_all_hidden(all_hidden);
        let on = band(key);
        with_projection(10.0, |projection| {
            let (painted, _) =
                painted(projection, own(&drawings, None), &on, DrawPass::OverCandles);
            assert_eq!(painted, objects, "{label}: objects painted");
            let scene = projection.draft_scene(
                &drawings,
                Some(ChartPoint::at(98.0, 107.0)),
                (&on, 0),
                (HISTORY_RIGHT, TOTAL),
                (
                    &UNMEASURED,
                    quantick_appearance::ResolvedTheme::bundled_dark(),
                ),
            );
            assert_eq!(scene.is_some(), draft, "{label}: draft painted");
            // The hovered anchor completes the preview, and the hint sits on it.
            if let Some(scene) = scene {
                let hover = projection.drawing_screen_point(
                    ChartPoint::at(98.0, 107.0),
                    HISTORY_RIGHT,
                    TOTAL,
                    on.scale.as_ref().unwrap(),
                );
                assert_eq!(scene.cursor, Some(hover), "{label}: hint at the hover");
                assert!(!scene.scene.shapes.is_empty(), "{label}: preview shapes");
            }
        });
    }
}
