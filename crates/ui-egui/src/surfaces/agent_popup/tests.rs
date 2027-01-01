use crate::event_test_support::pointer_button;
use crate::paint_test_support::painted_text_center;
use super::*;
use crate::panel_test_support::TestPass as _;
use crate::surfaces::{SurfaceEnv, Surfaces};
use quantick_control_wire::notify::AgentPopup;

fn frame(
    registry: &mut Surfaces,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.test_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            assert_eq!(
                registry.draw_all(ctx, &SurfaceEnv::quiet(std::time::Instant::now())),
                SurfaceResponse::default()
            );
        },
    )
}

/// Locate the actual painted X, whose two diagonal strokes share a center.
fn close_center(output: &egui::FullOutput) -> egui::Pos2 {
    fn collect(shape: &egui::Shape, strokes: &mut Vec<[egui::Pos2; 2]>) {
        match shape {
            egui::Shape::LineSegment { points, .. } => {
                let delta = points[1] - points[0];
                if delta.x.abs() > 1.0 && (delta.x.abs() - delta.y.abs()).abs() < 0.01 {
                    strokes.push(*points);
                }
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, strokes);
                }
            }
            _ => {}
        }
    }
    let mut strokes = Vec::new();
    for shape in &output.shapes {
        collect(&shape.shape, &mut strokes);
    }
    for first in &strokes {
        for second in &strokes {
            let a = first[1] - first[0];
            let b = second[1] - second[0];
            let center = first[0].lerp(first[1], 0.5);
            if a.x * a.y * b.x * b.y < 0.0 && center.distance(second[0].lerp(second[1], 0.5)) < 0.01
            {
                return center;
            }
        }
    }
    panic!("the populated popup must paint a close X");
}

#[test]
fn painted_dismiss_and_window_close_clear_the_registered_popup() {
    for close_window in [false, true] {
        let ctx = egui::Context::default();
        let mut registry = Surfaces::default();
        assert_eq!(
            registry.agent_popup.update(Intent::Show(AgentPopup {
                title: "Assistant".to_owned(),
                message: "Inspect the latest volume".to_owned(),
                author: "popup regression".to_owned(),
            })),
            SurfaceResponse::default()
        );
        for _ in 0..3 {
            frame(&mut registry, &ctx, vec![]);
        }
        let painted = frame(&mut registry, &ctx, vec![]);
        assert!(painted_text_center(&painted, "Inspect the latest volume").is_some());
        assert!(painted_text_center(&painted, "Sent by popup regression").is_some());
        let pos = if close_window {
            close_center(&painted)
        } else {
            painted_text_center(&painted, "Dismiss").expect("the populated popup paints Dismiss")
        };
        for pressed in [true, false] {
            frame(
                &mut registry,
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    pointer_button(pos, pressed),
                ],
            );
        }
        assert!(registry.agent_popup.model_state.pending().is_none());
        let after = frame(&mut registry, &ctx, vec![]);
        assert!(painted_text_center(&after, "Inspect the latest volume").is_none());
        assert!(painted_text_center(&after, "Dismiss").is_none());
    }
}

#[test]
fn a_double_click_closes_one_popup_not_the_one_behind_it() {
    for close_window in [false, true] {
        let ctx = egui::Context::default();
        let mut registry = Surfaces::default();
        let popup = || AgentPopup {
            title: "Assistant".to_owned(),
            message: "Inspect the latest volume".to_owned(),
            author: "popup regression".to_owned(),
        };
        let _ = registry.agent_popup.update(Intent::Show(popup()));
        let _ = registry.agent_popup.update(Intent::Hold(popup()));
        for _ in 0..3 {
            frame(&mut registry, &ctx, vec![]);
        }
        let painted = frame(&mut registry, &ctx, vec![]);
        let pos = if close_window {
            close_center(&painted)
        } else {
            painted_text_center(&painted, "Dismiss").expect("Dismiss is painted")
        };
        for pressed in [true, false, true, false] {
            let click = pointer_button(pos, pressed);
            frame(&mut registry, &ctx, vec![egui::Event::PointerMoved(pos), click]);
        }
        let left = &mut registry.agent_popup;
        assert!(left.model_state.pending().is_some(), "the one behind stays");
        let _ = left.update(Intent::Dismiss);
        assert!(left.model_state.pending().is_none(), "the first one went");
    }
}
