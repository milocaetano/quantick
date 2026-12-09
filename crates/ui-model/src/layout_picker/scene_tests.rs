//! Golden paint lists of the picker's marks: every number pinned as written.
use quantick_appearance::layout_picker::ColourInks;
use quantick_workspace::canvas::LAYOUT_PRESETS;

use super::*;
use crate::layout_picker::{Anchor, Rect, Words};

fn plate(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Plate {
    Plate {
        at: Rect::new(x, y, w, h),
        radius,
        rgba: [10, 20, 30, 255],
    }
}

fn words() -> Mark {
    Mark::Words(Words {
        x: 0.0,
        y: 0.0,
        anchor: Anchor::Left,
        text: "Grid".into(),
        size: 12.0,
        bold: false,
        tracking: 0.0,
        width: 100.0,
        rgba: [0; 4],
        underline: false,
        lead: None,
    })
}

/// One line per prim; a mesh as its corners and triangles.
fn describe(prims: &[ScenePrim]) -> Vec<String> {
    let line = |prim: &ScenePrim| match prim {
        ScenePrim::Mesh(mesh) => {
            let corners = mesh.vertices.iter().map(|([x, y], _)| format!("{x},{y}"));
            let corners = corners.collect::<Vec<_>>().join(" ");
            format!("mesh {corners} {:?}", mesh.indices)
        }
        ScenePrim::Rect([l, t, r, b], radius, _) => format!("rect {l},{t} {r},{b} r{radius}"),
        ScenePrim::RectStroke([l, t, r, b], radius, edge) => {
            format!("outline {l},{t} {r},{b} r{radius} w{}", edge.width)
        }
        other => format!("{other:?}"),
    };
    prims.iter().map(line).collect()
}

/// Square fills share a mesh until another mark ends the run; words are left
/// to the painter and still end it; a rounded fill and an edge are shapes.
#[test]
fn square_fills_run_into_one_mesh_and_other_marks_keep_their_order() {
    let marks = [
        Mark::Fill(plate(1.0, 2.0, 3.0, 4.0, 0.0)),
        Mark::Fill(plate(5.0, 6.0, 1.0, 1.0, 0.0)),
        Mark::Edge(plate(0.0, 0.0, 10.0, 8.0, 3.0), 2.0),
        words(),
        Mark::Fill(plate(2.0, 2.0, 4.0, 4.0, 1.5)),
        Mark::Fill(plate(0.5, 0.5, 2.0, 2.0, 0.0)),
    ];
    assert_eq!(
        describe(&scene([100.0, 50.0], &marks)),
        [
            "mesh 101,52 104,52 101,56 104,56 105,56 106,56 105,57 106,57 \
             [0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7]",
            "outline 101,51 109,57 r2 w2",
            "rect 102,52 106,56 r1.5",
            "mesh 100.5,50.5 102.5,50.5 100.5,52.5 102.5,52.5 [0, 1, 2, 2, 1, 3]",
        ]
    );
    let ScenePrim::Mesh(mesh) = &scene([0.0, 0.0], &marks[..1])[0] else {
        panic!("a square fill is a mesh");
    };
    let ink = PremultipliedRgba::from_premultiplied([10, 20, 30, 255]);
    assert!(mesh.vertices.iter().all(|(_, rgba)| *rgba == ink));
}

/// A pane tree is fills alone: one mesh, four sides per pane plus the flow
/// pane's tint.
#[test]
fn a_pane_tree_paints_as_one_mesh() {
    let ink = PremultipliedRgba::from_premultiplied([200, 100, 50, 255]);
    let inks = ColourInks::panes(ink, ink);
    for preset in LAYOUT_PRESETS {
        let marks =
            crate::layout_picker::thumbnail(preset.tree, Rect::new(0.0, 0.0, 40.0, 14.0), &inks);
        let prims = scene([3.0, 4.0], &marks);
        assert_eq!(prims.len(), 1, "{}", preset.id);
        let ScenePrim::Mesh(mesh) = &prims[0] else {
            panic!("{}: a mesh", preset.id);
        };
        assert_eq!(mesh.vertices.len(), 4 * marks.len(), "{}", preset.id);
    }
}
