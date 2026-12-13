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
#[path = "workspace_menu_scene_tests.rs"]
mod workspace_menu_scene_tests;
