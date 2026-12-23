//! A plate paints the shapes of the rounded rectangles it replaced.

use eframe::egui::epaint::{CornerRadiusF32 as Radii, RectShape};
use eframe::egui::{Context, Pos2, Rect, Shape, StrokeKind::Middle, pos2};
use quantick_appearance::{Token, scene::ScenePrim, scene::Stroke};

use super::shape;

#[test]
fn plates_paint_the_shapes_of_the_rectangles_they_replaced() {
    let palette = crate::theme::get(&Context::default());
    let (fill, ink) = (*palette.get(Token::Inset), Token::Inset.into());
    let bounds = Rect::from_min_max(pos2(10.0, 20.0), pos2(50.0, 40.0));
    let outlined = RectShape::new(bounds, 4.0, fill, (1.0, fill), Middle);
    for (corners @ [nw, ne, sw, se], edge, want) in [
        ([1.0, 2.0, 3.0, 4.0], None, None),
        ([4.0; 4], Some(Stroke { width: 1.0, ink }), Some(outlined)),
    ] {
        let want = want.unwrap_or(RectShape::filled(bounds, Radii { nw, ne, sw, se }, fill));
        let prim = ScenePrim::Plate([10.0, 20.0, 50.0, 40.0], corners, ink, edge);
        assert_eq!(shape(Pos2::ZERO, &prim, &palette), Some(Shape::Rect(want)));
    }
}
