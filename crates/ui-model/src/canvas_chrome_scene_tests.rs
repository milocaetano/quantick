//! Golden paint lists for the canvas's own chrome: surface fills, dividers,
//! the focus frame, and folded-pane rails.
use quantick_appearance::Token;
use quantick_appearance::scene::testkit::assert_golden;
use quantick_workspace::canvas::{CanvasRect, RailLook};

use super::*;

#[test]
fn surface_fill_and_divider_emit_sharp_rects() {
    assert_golden(
        &[surface_fill(
            [0.0, 0.0, 400.0, 300.0],
            Token::FlowSurface.into(),
        )],
        &["rect 0,0 400,300 r0 FlowSurface*1"],
    );
    assert_eq!(divider([100.0, 0.0, 101.0, 300.0], false), None);
    let shown = divider([100.0, 0.0, 101.0, 300.0], true).expect("visible divider");
    assert_golden(&[shown], &["rect 100,0 101,300 r0 Border*1"]);
}

#[test]
fn focus_frame_insets_by_half_the_stroke() {
    assert_golden(
        &[focus_frame([10.0, 20.0, 310.0, 220.0], 2.0)],
        &["outline 11,21 309,219 r0 w2 WidgetActiveBorder*1"],
    );
}

#[test]
fn rail_maps_workspace_marks_to_rest_and_hover_tokens() {
    let area = CanvasRect::new(0.0, 0.0, 800.0, 600.0);
    let box_rect = CanvasRect::new(0.0, 0.0, 8.0, 600.0);
    let look = RailLook::on(box_rect, area, (false, true), 1);

    let rest = rail(box_rect, look, false);
    let hot = rail(box_rect, look, true);
    assert_eq!(rest.len(), hot.len());
    assert!(!rest.is_empty());

    let rest_tokens: Vec<Token> = rest
        .iter()
        .map(|prim| match prim {
            ScenePrim::Rect(_, r, Ink::Token(token, alpha)) => {
                assert_eq!(*r, 0.0);
                assert_eq!(*alpha, 1.0);
                *token
            }
            other => panic!("unexpected rail prim: {other:?}"),
        })
        .collect();
    assert!(rest_tokens.contains(&Token::RailBand));
    assert!(rest_tokens.contains(&Token::RailGrip));

    let hot_tokens: Vec<Token> = hot
        .iter()
        .map(|prim| match prim {
            ScenePrim::Rect(_, _, Ink::Token(token, _)) => *token,
            other => panic!("unexpected rail prim: {other:?}"),
        })
        .collect();
    assert!(hot_tokens.contains(&Token::RailBandHover));
    assert!(hot_tokens.contains(&Token::RailGripHover));
}
