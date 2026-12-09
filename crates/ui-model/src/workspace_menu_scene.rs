//! Headless [`ScenePrim`] builders for [`crate::workspace_menu`] marks and
//! sheet borders.
//!
//! Turns every non-text [`Mark`] (plates, colour swatches, shaded HSV meshes,
//! hatched strips and layout-tree thumbnails) into paint primitives so the
//! desktop shell blits them through `scene_painter` without direct painter
//! calls.

use quantick_appearance::color::{RgbaExt, TRANSPARENT};
use quantick_appearance::layout_picker::ColourInks;
use quantick_appearance::scene::{Ink, Mesh, ScenePrim, Stroke};
use quantick_appearance::workspace_menu::mixed;
use quantick_appearance::{PremultipliedRgba, ResolvedTheme, Token};

use crate::layout_picker;
use crate::workspace_menu::{Area, Mark, Plate};

fn rect(origin: [f32; 2], area: Area) -> [f32; 4] {
    let left = origin[0] + area.x;
    let top = origin[1] + area.y;
    [left, top, left + area.w, top + area.h]
}

fn rgb([r, g, b]: [u8; 3]) -> PremultipliedRgba {
    PremultipliedRgba::from_rgb(r, g, b)
}

/// The sheet's outer border, painted over its blocks.
#[must_use]
pub fn sheet_rim(bounds: [f32; 4], edge: Token, border: f32, radius: f32) -> ScenePrim {
    ScenePrim::RectStroke(
        bounds,
        radius,
        Stroke {
            width: border,
            ink: edge.into(),
        },
    )
}

/// One rounded [`Plate`] at `origin`, mixing its tint against `theme`.
#[must_use]
pub fn plate_prim(origin: [f32; 2], plate: &Plate, theme: &ResolvedTheme) -> ScenePrim {
    let solid = |token: Token| theme.color(token).to_array();
    let base = match (plate.toward, plate.fill) {
        (Some(toward), Some(token)) => rgb(mixed(solid(token), toward)),
        (_, Some(token)) => theme.color(token),
        (_, None) => TRANSPARENT,
    };
    let fill = Ink::Rgba(base.gamma_multiply(f32::from(plate.alpha) / 255.0));
    let edge = plate.edge.map(|token| Stroke {
        width: 1.0,
        ink: token.into(),
    });
    ScenePrim::Plate(rect(origin, plate.at), [plate.radius; 4], fill, edge)
}

/// Paint primitives for a non-text [`Mark`] at `origin`.
///
/// [`Mark::Text`] returns an empty list because its tracking and truncation
/// state are resolved against the window's font layout.
#[must_use]
pub fn mark_prims(origin: [f32; 2], mark: &Mark, theme: &ResolvedTheme) -> Vec<ScenePrim> {
    match mark {
        Mark::Box(plate) => vec![plate_prim(origin, plate, theme)],
        Mark::Text(_) => Vec::new(),
        Mark::Tree(area, tree) => {
            let inks = ColourInks::panes(theme.color(Token::Accent), theme.color(Token::TextFaint));
            let at =
                layout_picker::Rect::new(origin[0] + area.x, origin[1] + area.y, area.w, area.h);
            let marks = layout_picker::thumbnail(tree, at, &inks);
            layout_picker::scene::scene([0.0, 0.0], &marks)
        }
        Mark::Colour { at, radius, rgb: c } => {
            vec![ScenePrim::Rect(
                rect(origin, *at),
                *radius,
                Ink::Rgba(rgb(*c)),
            )]
        }
        Mark::Shade(corners) => {
            let vertices = corners
                .iter()
                .map(|([x, y], c)| ([origin[0] + *x, origin[1] + *y], rgb(*c)))
                .collect();
            vec![ScenePrim::Mesh(Mesh {
                vertices,
                indices: vec![0, 1, 2, 0, 2, 3],
            })]
        }
        Mark::Hatch { at, ink, alpha } => {
            let [x0, y0, x1, y1] = rect(origin, *at);
            let (w, h) = (x1 - x0, y1 - y0);
            if !(w > 0.0 && h > 0.0) {
                return Vec::new();
            }
            let stroke = Stroke {
                width: 1.0,
                ink: Ink::Token(*ink, f32::from(*alpha) / 255.0),
            };
            let mut prims = Vec::new();
            for step in (0..(w + h) as i32).step_by(6) {
                let s = step as f32;
                let t_min = ((h - s) / h).max(0.0);
                let t_max = ((w + h - s) / h).min(1.0);
                if t_min < t_max {
                    let from_x = x0 + s - h;
                    let from = [from_x + t_min * h, y1 - t_min * h];
                    let to = [from_x + t_max * h, y1 - t_max * h];
                    prims.push(ScenePrim::Segment([from, to], stroke));
                }
            }
            prims
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quantick_appearance::Appearance;
    use quantick_workspace::canvas::{PaneKind, PaneTree};

    fn dark_theme() -> ResolvedTheme {
        Appearance::default().resolved().clone()
    }

    #[test]
    fn sheet_rim_emits_stroked_rect() {
        let rim = sheet_rim([0.0, 0.0, 200.0, 300.0], Token::Border, 1.0, 5.5);
        assert_eq!(
            rim,
            ScenePrim::RectStroke(
                [0.0, 0.0, 200.0, 300.0],
                5.5,
                Stroke {
                    width: 1.0,
                    ink: Token::Border.into(),
                },
            )
        );
    }

    #[test]
    fn shade_emits_two_triangle_mesh() {
        let theme = dark_theme();
        let corners = [
            ([0.0, 0.0], [255, 255, 255]),
            ([100.0, 0.0], [255, 0, 0]),
            ([100.0, 100.0], [0, 0, 0]),
            ([0.0, 100.0], [0, 0, 0]),
        ];
        let prims = mark_prims([10.0, 20.0], &Mark::Shade(corners), &theme);
        assert_eq!(prims.len(), 1);
        match &prims[0] {
            ScenePrim::Mesh(mesh) => {
                assert_eq!(mesh.vertices.len(), 4);
                assert_eq!(mesh.vertices[0].0, [10.0, 20.0]);
                assert_eq!(mesh.vertices[2].0, [110.0, 120.0]);
                assert_eq!(mesh.indices, vec![0, 1, 2, 0, 2, 3]);
            }
            other => panic!("expected Mesh, got {other:?}"),
        }
    }

    #[test]
    fn hatch_clips_diagonal_segments_inside_area() {
        let theme = dark_theme();
        let mark = Mark::Hatch {
            at: Area {
                x: 4.0,
                y: 8.0,
                w: 24.0,
                h: 12.0,
            },
            ink: Token::TextMuted,
            alpha: 128,
        };
        let prims = mark_prims([10.0, 20.0], &mark, &theme);
        assert!(!prims.is_empty());
        for prim in &prims {
            match prim {
                ScenePrim::Segment([a, b], _) => {
                    for [x, y] in [a, b] {
                        assert!(*x >= 14.0 - 1e-4 && *x <= 38.0 + 1e-4, "x={x}");
                        assert!(*y >= 28.0 - 1e-4 && *y <= 40.0 + 1e-4, "y={y}");
                    }
                }
                other => panic!("expected Segment, got {other:?}"),
            }
        }
    }

    #[test]
    fn tree_and_colour_emit_scene_prims() {
        let theme = dark_theme();
        let area = Area {
            x: 0.0,
            y: 0.0,
            w: 26.0,
            h: 14.0,
        };
        let colour = mark_prims(
            [5.0, 5.0],
            &Mark::Colour {
                at: area,
                radius: 3.0,
                rgb: [10, 20, 30],
            },
            &theme,
        );
        assert_eq!(
            colour,
            vec![ScenePrim::Rect(
                [5.0, 5.0, 31.0, 19.0],
                3.0,
                Ink::Rgba(PremultipliedRgba::from_rgb(10, 20, 30)),
            )]
        );
        let tree = mark_prims(
            [5.0, 5.0],
            &Mark::Tree(area, PaneTree::pane(0, PaneKind::Flow)),
            &theme,
        );
        assert!(!tree.is_empty());
    }
}
