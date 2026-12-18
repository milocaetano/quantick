use super::*;
use crate::panel_test_support::TestPass as _;
use std::time::Instant;

#[test]
fn registered_preview_paints_words_and_authoritative_geometry_in_same_frame() {
    let focused = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
    let preview = focused.translate(egui::vec2(400.0, 0.0));
    // Preserve all four original painted-word cases, plus real-over-forced precedence.
    for (forced, real, focus, expected) in [
        (false, None, Some(focused), None),
        (false, Some(preview), None, Some(preview)),
        (true, None, Some(focused), Some(focused)),
        (true, None, None, None),
        (true, Some(preview), Some(focused), Some(preview)),
    ] {
        let ctx = egui::Context::default();
        let mut registry = super::super::Surfaces::default();
        quantick_feed::hooks::captured::set_on_this_thread(Some(&[(
            "QUANTICK_INDICATOR_PREVIEW",
            if forced { "1" } else { "0" },
        )]));
        let output = ctx.test_pass(Default::default(), |ctx| {
            registry.draw_all(
                ctx,
                &SurfaceEnv {
                    indicator_preview_area: real,
                    focused_chart_area: focus,
                    ..SurfaceEnv::quiet(Instant::now())
                },
            );
        });
        quantick_feed::hooks::captured::set_on_this_thread(None);
        let painted = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == WATERMARK_TEXT => Some(text),
                _ => None,
            });
        assert_eq!(painted.is_some(), expected.is_some());
        if let Some(rect) = expected {
            let text = painted.unwrap();
            let bounds = text.galley.rect.translate(text.pos.to_vec2());
            assert!((bounds.center().x - rect.center().x).abs() < 1.0);
            assert!((bounds.top() - rect.top() - WATERMARK_TOP_OFFSET_PX).abs() < 1.0);
        }
    }
}
