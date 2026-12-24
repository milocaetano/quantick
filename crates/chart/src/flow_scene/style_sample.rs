//! The small picture a bubble style is picked by: a few fixed prints drawn
//! with the style's own settings by the chart's own bubble functions, so
//! the picture is the look and never a drawing of it.

use super::bubble::{BubbleColors, SPHERE_LIGHT_OFFSET, SphereShading, add_sector, bubble_colors};
use super::heatmap::palette_of;
use super::preview::{PreviewBubble, preview_bubble};
use crate::flow_geometry::FlowRect;
use quantick_appearance::scene::{Ink, Mesh, Quads, ScenePrim, Stroke};
use quantick_appearance::{PremultipliedRgba, ResolvedTheme, Token};
use quantick_engine::Side;
use quantick_orderflow::config::dressing::flow::ordinary_colors_with;
use quantick_orderflow::config::painting::PIE_START_ANGLE;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::{BubbleStyle, TickLook};

/// The share of the picture's height the largest print's radius may take.
const RADIUS_SHARE: f32 = 0.34;
/// The lamp's plate and outline, unlit and lit, and its lit bulb: the lamp
/// is an object with its own colours on either ground.
const LAMP_PLATE: [u8; 3] = [0xee, 0xf0, 0xf3];
const LAMP_EDGE: [u8; 3] = [0x4a, 0x51, 0x5c];
const LAMP_PLATE_LIT: [u8; 3] = [0xff, 0xf6, 0xda];
const LAMP_EDGE_LIT: [u8; 3] = [0xb8, 0x7a, 0x00];
/// The lit lamp's yellow, the same on the page and on the band's small key.
pub const LAMP_LIT: [u8; 3] = [0xff, 0xc8, 0x3d];
const LAMP_LINE_PX: f32 = 2.6;
/// The steps a colour look's ramp is drawn in.
const RAMP_STEPS: f32 = 8.0;
/// The sample prints: where in the picture (x, y as shares of it), the
/// normalized size, and the buy share.
const PRINTS: [(f32, f32, f32, f32); 4] = [
    (0.16, 0.62, 0.30, 1.0),
    (0.40, 0.50, 1.00, 0.7),
    (0.66, 0.66, 0.55, 0.0),
    (0.87, 0.34, 0.12, 1.0),
];

fn at(rect: FlowRect, x: f32, y: f32) -> [f32; 2] {
    [
        rect.left + (rect.right - rect.left) * x,
        rect.top + (rect.bottom - rect.top) * y,
    ]
}

/// `bubbles` with its radii scaled down until the largest fits `rect`.
fn fitted(rect: FlowRect, bubbles: &BubbleStyle) -> BubbleStyle {
    let room = (rect.bottom - rect.top) * RADIUS_SHARE;
    let scale = (room / bubbles.max_radius.max(1.0)).min(1.0);
    BubbleStyle {
        min_radius: bubbles.min_radius * scale,
        max_radius: bubbles.max_radius * scale,
        ..bubbles.clone()
    }
}

/// A Tape bubble style's picture inside `rect`.
#[must_use]
pub fn tape_sample(rect: FlowRect, bubbles: &BubbleStyle, colors: &BubbleColors) -> Vec<ScenePrim> {
    let style = fitted(rect, bubbles);
    let mut prims = Vec::new();
    for (x, y, size, buy_share) in PRINTS {
        let print = PreviewBubble {
            center: at(rect, x, y),
            size,
            side: if buy_share >= 0.5 {
                Side::Buy
            } else {
                Side::Sell
            },
            linked_reduction: false,
            buy_share,
        };
        preview_bubble(&mut prims, print, &style, colors);
    }
    prims
}

/// The picture of an L2 colour look inside `rect`: `style`'s own ramp from
/// the smallest level on the left to the largest on the right.
#[must_use]
pub fn colours_sample(rect: FlowRect, style: &OrderflowRenderStyle) -> Vec<ScenePrim> {
    let mut quads = Quads::default();
    let x = |step: u8| rect.left + (rect.right - rect.left) * f32::from(step) / RAMP_STEPS;
    for step in 0..RAMP_STEPS as u8 {
        let ink = |step: u8| super::rgba(style.thermal_rgb(f32::from(step) / RAMP_STEPS), 1.0);
        let strip = [x(step), rect.top, x(step + 1), rect.bottom];
        quads.gradient_rect(strip, ink(step), ink(step + 1));
    }
    vec![ScenePrim::Quads(quads)]
}

/// The ground's lamp inside `rect`, on its own plate: a filled yellow bulb
/// in its glow when `on`, the white ground; an outline when off, the dark one.
#[must_use]
pub fn lamp_sample(rect: FlowRect, on: bool) -> Vec<ScenePrim> {
    let plate = |rgb: [u8; 3]| Ink::Rgba(super::rgba(rgb, 1.0));
    let radius = ((rect.bottom - rect.top) * 0.24).min((rect.right - rect.left) * 0.32);
    let centre = at(rect, 0.5, 0.42);
    let (half, top) = (radius * 0.42, centre[1] + radius * 0.9);
    let socket = [centre[0] - half, top, centre[0] + half, top + radius * 0.6];
    let whole = [rect.left, rect.top, rect.right, rect.bottom];
    let line = |rgb| Stroke {
        width: LAMP_LINE_PX,
        ink: plate(rgb),
    };
    if on {
        let glow = Ink::Rgba(super::rgba(LAMP_LIT, 0.35));
        vec![
            ScenePrim::Rect(whole, 0.0, plate(LAMP_PLATE_LIT)),
            ScenePrim::Circle(centre, radius * 1.35, glow),
            ScenePrim::OutlinedCircle(centre, radius, plate(LAMP_LIT), line(LAMP_EDGE_LIT)),
            ScenePrim::Rect(socket, 2.0, plate(LAMP_EDGE_LIT)),
        ]
    } else {
        vec![
            ScenePrim::Rect(whole, 0.0, plate(LAMP_PLATE)),
            ScenePrim::Ring(centre, radius, line(LAMP_EDGE)),
            ScenePrim::RectStroke(socket, 2.0, line(LAMP_EDGE)),
        ]
    }
}

/// A Trail bubble style's picture inside `rect`: `tick`'s spheres, or the
/// theme's two-colour regions when the Trail wears none.
#[must_use]
pub fn trail_sample(
    rect: FlowRect,
    tick: Option<TickLook>,
    canvas: [u8; 4],
    resolved: &ResolvedTheme,
) -> Vec<ScenePrim> {
    let spheres = tick.map(|(tick, theme)| {
        let mut style = OrderflowRenderStyle::default();
        style.resolve_palette(theme, &resolved.orderflow);
        let bubbles = tick.bubbles();
        let colors = bubble_colors(&palette_of(&style), &bubbles);
        (bubbles, [colors.buy, colors.sell])
    });
    let regions = || {
        let sides = [Token::FlowBuy, Token::FlowSell].map(|token| resolved.color(token).to_array());
        ordinary_colors_with(sides, canvas, 1.0).map(PremultipliedRgba::from_premultiplied)
    };
    let (sides, light) = match &spheres {
        Some((_, sides)) => (*sides, SPHERE_LIGHT_OFFSET),
        None => (regions(), 0.0),
    };
    let room = (rect.bottom - rect.top) * RADIUS_SHARE;
    let mut mesh = Mesh::default();
    for (x, y, size, buy_share) in PRINTS {
        let radius = (room * size.sqrt()).max(2.0);
        let mut angle = PIE_START_ANGLE;
        for (side, share) in [(0, buy_share), (1, 1.0 - buy_share)] {
            let sweep = share * std::f32::consts::TAU;
            let shading = match &spheres {
                Some((style, _)) => SphereShading::sphere(sides[side], style).faded(style.opacity),
                None => SphereShading::flat(sides[side]),
            };
            add_sector(
                &mut mesh,
                at(rect, x, y),
                radius,
                angle,
                sweep,
                shading,
                light,
            );
            angle += sweep;
        }
    }
    vec![ScenePrim::Mesh(mesh)]
}

#[cfg(test)]
#[path = "style_sample_tests.rs"]
mod tests;
