//! A style's picture stays inside its frame and tells the styles apart.

use super::super::bubble_support::{bookmap_colors, rect};
use super::{lamp_sample, tape_sample, trail_sample};
use crate::flow_geometry::FlowRect;
use quantick_appearance::ResolvedTheme;
use quantick_appearance::scene::ScenePrim;
use quantick_orderflow::config::theme::PaletteChoice;
use quantick_orderflow::{BubbleStyle, TickBubbleStyle};

const CANVAS: [u8; 4] = [10, 12, 16, 255];

/// Every point a picture's filled shapes reach.
fn reach(prims: &[ScenePrim]) -> Vec<[f32; 2]> {
    let mut points = Vec::new();
    for prim in prims {
        match prim {
            ScenePrim::Circle([x, y], radius, _)
            | ScenePrim::OutlinedCircle([x, y], radius, ..)
            | ScenePrim::Ring([x, y], radius, _) => {
                points.extend([[x - radius, y - radius], [x + radius, y + radius]]);
            }
            ScenePrim::Mesh(mesh) => points.extend(mesh.vertices.iter().map(|(at, _)| *at)),
            _ => {}
        }
    }
    points
}

fn inside(frame: FlowRect, prims: &[ScenePrim]) -> bool {
    let points = reach(prims);
    !points.is_empty()
        && points.iter().all(|[x, y]| {
            (frame.left..=frame.right).contains(x) && (frame.top..=frame.bottom).contains(y)
        })
}

#[test]
fn a_tape_picture_fits_its_frame_whatever_radius_the_style_asks() {
    let frame = rect(86.0, 44.0);
    for max_radius in [4.0, 18.0, 80.0] {
        let style = BubbleStyle {
            max_radius,
            ..BubbleStyle::default()
        };
        let prims = tape_sample(frame, &style, &bookmap_colors(&style));
        assert!(inside(frame, &prims), "max radius {max_radius}");
    }
}

#[test]
fn a_trail_picture_fits_its_frame_and_spheres_differ_from_regions() {
    let frame = rect(86.0, 44.0);
    let theme = ResolvedTheme::bundled_dark();
    let spheres = Some((TickBubbleStyle::at_least(1_000.0), PaletteChoice::Inherited));
    let pictures = [None, spheres].map(|tick| trail_sample(frame, tick, CANVAS, theme));
    for picture in &pictures {
        assert!(inside(frame, picture));
    }
    assert_ne!(pictures[0], pictures[1], "the two styles read apart");
}

#[test]
fn the_lamp_fits_its_frame_and_reads_lit_or_not() {
    for frame in [rect(84.0, 112.0), rect(86.0, 44.0)] {
        let (on, off) = (lamp_sample(frame, true), lamp_sample(frame, false));
        assert!(inside(frame, &on) && inside(frame, &off));
        let filled = |prim: &ScenePrim| matches!(prim, ScenePrim::OutlinedCircle(..));
        assert!(on.iter().any(filled) && !off.iter().any(filled));
        assert!(off.iter().any(|prim| matches!(prim, ScenePrim::Ring(..))));
    }
}
