use super::*;

#[test]
fn g6_characterization_hidden_badges_and_actual_stage_order() {
    let band = g6_badge_band(20.0);
    for (hidden, all_hidden) in [(false, false), (true, false), (false, true)] {
        let (mut pane, anchors) = g6_badge_pane();
        pane.drawings.items_mut()[0].hidden = hidden;
        let rectangle = quantick_drawings::DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.id() == quantick_drawings::RECTANGLE_TOOL_ID)
            .unwrap();
        pane.drawings.place(rectangle, ChartPoint::at(92.0, 102.0));
        pane.drawings
            .draft_mut()
            .unwrap()
            .style
            .set_color32(egui::Color32::from_rgb(227, 91, 17));
        pane.gestures.hover = Some(ChartPoint::at(98.0, 107.0));
        pane.drawings.set_all_hidden(all_hidden);
        let under = g6_badge_output((&pane, &anchors), &band, DrawPass::UnderCandles);
        assert!(under.shapes.iter().all(|shape| !matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.job.text.contains("G6-anchored"))));
        assert!(under.shapes.iter().all(|shape| !matches!(&shape.shape, egui::epaint::Shape::Rect(rect) if rect.stroke.color == egui::Color32::from_rgb(227, 91, 17))));
        let output = g6_badge_output((&pane, &anchors), &band, DrawPass::OverCandles);
        let badges: Vec<_> = output.shapes.iter().enumerate().filter(|(_, shape)| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.job.text.contains("G6-anchored"))).collect();
        assert_eq!(
            badges.len(),
            1,
            "a hidden geometry still reports its strategy"
        );
        assert_eq!(badges[0].1.clip_rect, drawings::egui_rect(band.rect));
        // Which objects and drafts paint is the owner's (`band_scenes_tests`);
        // here, the order the pass lays them down around the badge.
        let object = output.shapes.iter().position(|shape| matches!(&shape.shape, egui::epaint::Shape::Rect(rect) if rect.stroke.color == egui::Color32::from_rgb(11, 77, 143)));
        let draft = output.shapes.iter().position(|shape| matches!(&shape.shape, egui::epaint::Shape::Rect(rect) if rect.stroke.color == egui::Color32::from_rgb(227, 91, 17)));
        if !hidden && !all_hidden {
            assert!(object.unwrap() < badges[0].0);
        }
        if !all_hidden {
            assert!(badges[0].0 < draft.unwrap());
        }
    }
}

#[test]
fn g6_characterization_all_bands_has_one_clipped_badge() {
    let (mut pane, anchors) = g6_badge_pane();
    // Retained object fixture, not a new strategy arming capability.
    pane.drawings.items_mut()[0].band = DrawingBand::AllBands;
    let bands = [g6_badge_band(20.0), g6_badge_band(250.0)];
    let output = egui::Context::default().test_pass(egui::RawInput::default(), |ctx| {
        for (index, band) in bands.iter().enumerate() {
            crate::pane::render_registry::DrawingPass {
                painter: &ctx.layer_painter(egui::LayerId::background()),
                band,
                band_index: index,
                drawings: &pane.drawings,
                projection: pane.drawing_projection(),
                history_right: 400.0,
                total: 100,
                pass: DrawPass::OverCandles,
                content_editing: pane.gestures.content_editing,
                hover: pane.gestures.hover,
            }
            .paint(pane.layer_renderers, &anchors, pane.closed_slots());
        }
    });
    let badges: Vec<_> = output.shapes.iter().filter(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.job.text.contains("G6-anchored"))).collect();
    assert_eq!(badges.len(), 1);
    assert_eq!(badges[0].clip_rect, drawings::egui_rect(bands[0].rect));
}

#[test]
fn g6_characterization_band_metadata_precedes_cached_geometry() {
    let mut pane = pane_with_indicator("native.cvd", vec![vec![1.0]]);
    let view = &pane.indicators.all()[0];
    let slot = view.slot;
    let key = crate::bands::pane_key(view);
    let mut drawing = g6_badge_pane().0.drawings.items()[0].clone();
    drawing.band = DrawingBand::Indicator(key);
    assert!(pane.frame.bands.is_empty());
    assert!(matches!(
        crate::bands::label_for(&pane.indicators, &drawing),
        bands::BandLabel::Indicator(_)
    ));
    let view = pane.indicators.view_mut(slot).unwrap();
    view.sizing = PaneSizing::Collapsed;
    view.hidden = true;
    view.error = Some(quantick_indicators::EvalError {
        bar_index: 0,
        message: "fixture".to_owned(),
    });
    assert!(
        crate::bands::label_for(&pane.indicators, &drawing)
            .hint()
            .unwrap()
            .contains("in error")
    );
    pane.indicators.view_mut(slot).unwrap().error = None;
    assert!(
        crate::bands::label_for(&pane.indicators, &drawing)
            .hint()
            .unwrap()
            .contains("is hidden")
    );
    pane.indicators.view_mut(slot).unwrap().hidden = false;
    assert!(
        crate::bands::label_for(&pane.indicators, &drawing)
            .hint()
            .unwrap()
            .contains("is collapsed")
    );
    pane.indicators.remove(slot);
    assert!(matches!(
        crate::bands::label_for(&pane.indicators, &drawing),
        bands::BandLabel::Parked(_)
    ));
    assert!(pane.frame.bands.is_empty());
}

#[test]
fn g6_characterization_mutable_contribution_keeps_original_stage_decisions() {
    use super::render_registry::{Contribution, Package, RenderRegistry};
    static REGISTRY: std::sync::OnceLock<RenderRegistry> = std::sync::OnceLock::new();
    const PACKAGE: Package = Package {
        layers: &[],
        contributions: &[
            Contribution::Drawings(|pass| {
                pass.pass = match pass.pass {
                    DrawPass::UnderCandles => DrawPass::OverCandles,
                    DrawPass::OverCandles => DrawPass::UnderCandles,
                };
            }),
            Contribution::DrawingDraft(|pass| {
                assert!(pass.pass == DrawPass::UnderCandles);
                let rect = drawings::egui_rect(pass.band.rect);
                pass.painter.with_clip_rect(rect).text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "G6-draft-mutated-under",
                    egui::FontId::proportional(12.0),
                    egui::Color32::WHITE,
                );
            }),
        ],
    };
    let (mut pane, anchors) = g6_badge_pane();
    pane.layer_renderers = REGISTRY.get_or_init(|| RenderRegistry::new(&[PACKAGE]).unwrap());
    let band = g6_badge_band(20.0);
    let under = g6_badge_output((&pane, &anchors), &band, DrawPass::UnderCandles);
    assert!(
        under
            .shapes
            .iter()
            .all(|shape| !matches!(&shape.shape, egui::epaint::Shape::Text(_)))
    );
    let over = g6_badge_output((&pane, &anchors), &band, DrawPass::OverCandles);
    let texts: Vec<_> = over
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) => {
                Some((shape.clip_rect, text.galley.job.text.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 2);
    assert!(texts[0].1.contains("G6-anchored"));
    assert_eq!(texts[1].1, "G6-draft-mutated-under");
    assert!(
        texts
            .iter()
            .all(|(clip, _)| *clip == drawings::egui_rect(band.rect))
    );
}
