//! The picker's marks as scene prims, in window points: square fills as one
//! exact-pixel mesh per run, rounded fills and edges as shapes. Words are not
//! here: they need the window's text layout, so the painter lays them out
//! between the runs this returns.
use quantick_appearance::PremultipliedRgba;
use quantick_appearance::scene::{Mesh, ScenePrim, Stroke};

use super::{Mark, Plate};

/// `marks` placed from `origin`, in order. Consecutive square fills share one
/// mesh, each its own two triangles; any other mark ends the run. Words are
/// skipped, so a list of only fills and edges (a pane tree) paints whole.
#[must_use]
pub fn scene([x, y]: [f32; 2], marks: &[Mark]) -> Vec<ScenePrim> {
    let place = |plate: &Plate| {
        let (left, top) = (x + plate.at.x, y + plate.at.y);
        [left, top, left + plate.at.w, top + plate.at.h]
    };
    let (mut prims, mut mesh) = (Vec::new(), Mesh::default());
    for mark in marks {
        if let Mark::Fill(plate) = mark
            && plate.radius == 0.0
        {
            exact_rect(&mut mesh, place(plate), plate.rgba);
            continue;
        }
        if !mesh.vertices.is_empty() {
            prims.push(ScenePrim::Mesh(std::mem::take(&mut mesh)));
        }
        match mark {
            Mark::Fill(plate) => {
                let ink = PremultipliedRgba::from_premultiplied(plate.rgba).into();
                prims.push(ScenePrim::Rect(place(plate), plate.radius, ink));
            }
            Mark::Edge(plate, width) => {
                let half = width / 2.0;
                let [left, top, right, bottom] = place(plate);
                let inside = [left + half, top + half, right - half, bottom - half];
                let edge = Stroke {
                    width: *width,
                    ink: PremultipliedRgba::from_premultiplied(plate.rgba).into(),
                };
                prims.push(ScenePrim::RectStroke(inside, plate.radius - half, edge));
            }
            Mark::Words(_) => {}
        }
    }
    if !mesh.vertices.is_empty() {
        prims.push(ScenePrim::Mesh(mesh));
    }
    prims
}

/// A flat box as two triangles on its exact corners: top left, top right,
/// bottom left, bottom right, split on the top-right to bottom-left diagonal.
fn exact_rect(mesh: &mut Mesh, [left, top, right, bottom]: [f32; 4], rgba: [u8; 4]) {
    let base = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
    let ink = PremultipliedRgba::from_premultiplied(rgba);
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base + 2, base + 1, base + 3]);
    for corner in [[left, top], [right, top], [left, bottom], [right, bottom]] {
        mesh.vertices.push((corner, ink));
    }
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
