//! Golden paint lists of the indicator pane's vertical guide over fixed
//! inputs: a pane from y 20 to 38, so the guide is three dashes, the last cut
//! by the pane's bottom. Each list is pinned prim by prim, in both themes.
use super::*;

const PANE: FlowRect = FlowRect {
    left: 10.0,
    top: 20.0,
    right: 110.0,
    bottom: 38.0,
};

fn light() -> ResolvedTheme {
    ResolvedTheme::parse(quantick_appearance::LIGHT).expect("the bundled light theme parses")
}

/// One line per prim, every number as written.
fn describe(prims: &[ScenePrim]) -> Vec<String> {
    prims
        .iter()
        .map(|prim| match prim {
            ScenePrim::Segment(
                [[x0, y0], [x1, y1]],
                Stroke {
                    width,
                    ink: Ink::Rgba(rgba),
                },
            ) => {
                let [r, g, b, a] = rgba.to_array();
                format!("segment {x0},{y0} {x1},{y1} w{width} #{r:02x}{g:02x}{b:02x}{a:02x}")
            }
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn the_guide_is_dashed_down_the_pane_and_cut_at_its_bottom_in_each_theme() {
    for (name, theme, ink) in [
        ("dark", ResolvedTheme::default(), "#3f434a6b"),
        ("light", light(), "#2222226b"),
    ] {
        let expected = [
            format!("segment 42,20 42,24 w1 {ink}"),
            format!("segment 42,28 42,32 w1 {ink}"),
            format!("segment 42,36 42,38 w1 {ink}"),
        ];
        assert_eq!(
            describe(&guide_scene(PANE, 42.0, &theme)),
            expected,
            "{name}"
        );
    }
}

#[test]
fn the_guide_is_drawn_on_the_pane_edges_and_nowhere_outside() {
    let theme = ResolvedTheme::default();
    for (x, dashes) in [(9.9, 0), (10.0, 3), (110.0, 3), (110.1, 0)] {
        assert_eq!(guide_scene(PANE, x, &theme).len(), dashes, "x = {x}");
    }
    let flat = FlowRect {
        bottom: PANE.top,
        ..PANE
    };
    assert!(
        guide_scene(flat, 42.0, &theme).is_empty(),
        "a pane with no height"
    );
}
