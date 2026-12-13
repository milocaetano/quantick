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
