//! The order-flow pane's scenes: what its layers paint, built headlessly
//! from the render style and the pane's geometry and handed to the window's
//! one scene painter.

use crate::flow_geometry::FlowRect;
use quantick_appearance::PremultipliedRgba;
use quantick_appearance::color::rgba_unmultiplied;
use quantick_appearance::scene::{Ink, ScenePrim, Stroke};
use quantick_orderflow::config::theme::finite_unit;

pub mod bbo_lines;
pub mod heatmap;
pub mod lane;
pub mod legend;
pub mod liquidity_events;

#[cfg(test)]
mod heatmap_tests;
#[cfg(test)]
mod lane_tests;
#[cfg(test)]
mod legend_tests;

/// Prims the painter clips to one box: a layer paints inside its own pane.
#[derive(Debug, Clone, PartialEq)]
pub struct ClippedScene {
    pub clip: FlowRect,
    pub prims: Vec<ScenePrim>,
}

/// `rgb` at `alpha` of full opacity, as straight (unmultiplied) bytes.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a unit alpha scaled to 255 stays in u8 range"
)]
fn rgba(rgb: [u8; 3], alpha: f32) -> PremultipliedRgba {
    let alpha = (finite_unit(alpha) * 255.0).round() as u8;
    rgba_unmultiplied(rgb[0], rgb[1], rgb[2], alpha)
}

fn stroke(width: f32, ink: PremultipliedRgba) -> Stroke {
    Stroke {
        width,
        ink: Ink::Rgba(ink),
    }
}

/// A vertical line down `x` from `top` to `bottom`, cut into `dash` long
/// segments `gap` apart.
fn dashed_vertical(
    prims: &mut Vec<ScenePrim>,
    x: f32,
    [top, bottom]: [f32; 2],
    [dash, gap]: [f32; 2],
    stroke: Stroke,
) {
    let (dash, gap) = (dash.max(0.5), gap.max(0.0));
    let stroke = Stroke {
        width: stroke.width.max(0.5),
        ..stroke
    };
    let mut y = top;
    while y < bottom {
        let segment = [[x, y], [x, (y + dash).min(bottom)]];
        prims.push(ScenePrim::Segment(segment, stroke));
        y += dash + gap;
    }
}
