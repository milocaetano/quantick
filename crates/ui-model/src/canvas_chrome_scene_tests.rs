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

/// The handle inside its outline, in the token of its light; the count in the
/// outline's own colour, which is what reads on both fills.
#[test]
fn the_fold_handle_paints_its_outline_fill_and_count() {
    let handle = |width: f32, count, lit| RailHandle {
        rect: CanvasRect::new(100.0, 200.0, width, 36.0),
        radius: 2.0,
        count,
        lit,
    };
    assert_golden(
        &fold_handle(handle(4.0, None, false)),
        &[
            "rect 99,199 105,237 r3 FoldHandleEdge*1",
            "rect 100,200 104,236 r2 FoldHandle*1",
        ],
    );
    assert_golden(
        &fold_handle(handle(14.0, Some(3), true)),
        &[
            "rect 99,199 115,237 r3 FoldHandleEdge*1",
            "rect 100,200 114,236 r2 FoldHandleHover*1",
            "fixed \"3\" 107,218 Centre Proportional@11 bold FoldHandleEdge*1",
        ],
    );
}
