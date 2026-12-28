//! Golden paint lists for the canvas's own chrome: surface fills, dividers,
//! the focus frame, and the handle of a folded chart.
use quantick_appearance::Token;
use quantick_appearance::scene::testkit::assert_golden;
use quantick_workspace::canvas::{CanvasRect, RailHandle};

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
    let shown = |band| divider(band, true).expect("visible divider");
    assert_golden(
        &shown([100.0, 0.0, 106.0, 300.0]),
        &[
            "rect 100,0 106,300 r0 Chrome*1",
            "rect 100,0 101,300 r0 Border*1",
        ],
    );
    assert_golden(
        &shown([0.0, 100.0, 300.0, 106.0]),
        &[
            "rect 0,100 300,106 r0 Chrome*1",
            "rect 0,100 300,101 r0 Border*1",
        ],
    );
}

#[test]
fn focus_frame_insets_by_half_the_stroke() {
    assert_golden(
        &[focus_frame([10.0, 20.0, 310.0, 220.0], 2.0)],
        &["outline 11,21 309,219 r0 w2 WidgetActiveBorder*1"],
    );
}

/// The handle inside its outline, in the token of its light and of what it
/// lies on; a count at rest on a quieter fill in its own ink, lit in the
/// outline's.
#[test]
fn the_fold_handle_paints_its_outline_fill_and_count() {
    let handle = |width: f32, corners, outline, count, lit| RailHandle {
        rect: CanvasRect::new(100.0, 200.0, width, 36.0),
        corners,
        outline,
        count,
        lit,
    };
    let between = handle(4.0, [2.0; 4], [1.0, 2.0, 1.0, 2.0], None, false);
    let on_edge = handle(
        14.0,
        [0.0, 4.0, 0.0, 4.0],
        [0.0, 1.0, 1.0, 1.0],
        Some(3),
        true,
    );
    let (edge, rest, lit) = (
        Token::FoldHandleEdge.into(),
        Token::FoldHandle.into(),
        Token::FoldHandleHover.into(),
    );
    assert_eq!(
        fold_handle(between, false),
        [
            ScenePrim::Plate([99.0, 198.0, 105.0, 238.0], [3.0; 4], edge, None),
            ScenePrim::Plate([100.0, 200.0, 104.0, 236.0], [2.0; 4], rest, None),
        ]
    );
    let prims = fold_handle(on_edge, false);
    let shapes = [
        ScenePrim::Plate(
            [100.0, 199.0, 115.0, 237.0],
            [0.0, 5.0, 0.0, 5.0],
            edge,
            None,
        ),
        ScenePrim::Plate(
            [100.0, 200.0, 114.0, 236.0],
            [0.0, 4.0, 0.0, 4.0],
            lit,
            None,
        ),
    ];
    assert_eq!(prims[..2], shapes);
    assert!(matches!(&prims[2], ScenePrim::FixedText(run)
        if run.text == "3" && run.at == [107.0, 218.0] && run.align == Align::InkCentre
            && run.ink == Token::FoldHandleEdge.into()));
    let fills = |handle, on_flow| {
        let prims = fold_handle(handle, on_flow);
        (prims[1].clone(), prims.last().cloned())
    };
    let one =
        |fill: Token| ScenePrim::Plate([100.0, 200.0, 104.0, 236.0], [2.0; 4], fill.into(), None);
    assert_eq!(fills(between, true).0, one(Token::FlowKeyUnlitInk));
    let resting = RailHandle {
        lit: false,
        ..on_edge
    };
    let (fill, count) = fills(resting, true);
    assert!(matches!(fill, ScenePrim::Plate(_, _, ink, None) if ink == Token::FoldCount.into()));
    assert!(
        matches!(count, Some(ScenePrim::FixedText(run)) if run.ink == Token::FoldCountInk.into())
    );
}
