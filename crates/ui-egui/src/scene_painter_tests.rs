//! A plate paints the very shape the rounded rectangles it replaced did.

use eframe::egui::epaint::{CornerRadiusF32, RectShape};
use eframe::egui::{self, Pos2, Rect, Shape, StrokeKind, pos2};
use quantick_appearance::Token;
use quantick_appearance::scene::{ScenePrim, Stroke};

use super::{color, shape};

#[test]
fn plates_paint_the_shapes_of_the_rectangles_they_replaced() {
    let palette = crate::theme::get(&egui::Context::default());
    let fill = Token::Inset.into();
    let line = Stroke {
        width: 1.0,
        ink: Token::Border.into(),
    };
    let bounds = Rect::from_min_max(pos2(12.0, 24.0), pos2(52.0, 44.0));
    let corners = |nw, ne, sw, se| CornerRadiusF32 { nw, ne, sw, se };
    let filled = |rounding| RectShape::filled(bounds, rounding, color(&palette, fill));
    let rows: [(&str, ScenePrim, RectShape); 3] = [
        (
            "top and bottom radii",
            ScenePrim::Plate([10.0, 20.0, 50.0, 40.0], [3.0, 3.0, 0.0, 0.0], fill, None),
            filled(corners(3.0, 3.0, 0.0, 0.0)),
        ),
        (
            "a radius per corner",
            ScenePrim::Plate([10.0, 20.0, 50.0, 40.0], [3.0, 0.0, 3.0, 0.0], fill, None),
            filled(corners(3.0, 0.0, 3.0, 0.0)),
        ),
        (
            "one radius, filled and outlined",
            ScenePrim::Plate([10.0, 20.0, 50.0, 40.0], [4.0; 4], fill, Some(line)),
            RectShape::new(
                bounds,
                4.0,
                color(&palette, fill),
                egui::Stroke::new(1.0, color(&palette, line.ink)),
                StrokeKind::Middle,
            ),
        ),
    ];
    for (name, prim, want) in rows {
        let got = shape(Pos2::new(2.0, 4.0), &prim, &palette);
        assert_eq!(got, Some(Shape::Rect(want)), "{name}");
    }
}
