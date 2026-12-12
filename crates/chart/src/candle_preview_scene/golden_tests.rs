//! Golden paint lists of the appearance window's preview, in a fixed
//! 300 x 112 box at (10, 20): the default style from geometry, the grids
//! and the canvas's own ground, and the candles on device pixels at a DPI
//! sweep.
use quantick_appearance::ResolvedTheme;

use super::*;
use quantick_appearance::scene::testkit::{assert_golden, describe};

const BOX: [f32; 4] = [10.0, 20.0, 310.0, 132.0];

fn light() -> ResolvedTheme {
    ResolvedTheme::parse(quantick_appearance::LIGHT).expect("the bundled light theme parses")
}

/// The default style's preview: ground, price grid, four bands each side,
/// the rising then the falling candle, and the two bubbles over them.
const DEFAULT: [&str; 22] = [
    "rect 10,20 310,132 r4 #131722ff",
    "segment 10,48 310,48 w1 #1b202ba6",
    "segment 10,76 310,76 w1 #1b202ba6",
    "segment 10,104 310,104 w1 #1b202ba6",
    "segment 22,42 154,42 w2 #03304524",
    "segment 166,42 298,42 w2 #4c111a24",
    "segment 22,61 154,61 w2 #053b5436",
    "segment 166,61 298,61 w2 #5c172136",
    "segment 22,80 154,80 w2 #0847654e",
    "segment 166,80 298,80 w2 #6e1d294e",
    "segment 22,99 154,99 w2 #05385030",
    "segment 166,99 298,99 w2 #57151f30",
    "segment 118.00001,37 118.00001,61 w1 #63d6c0e6",
    "segment 118.00001,97 118.00001,118 w1 #63d6c0e6",
    "rect 103.00001,61 133,97 r0.75 #0d4e4833",
    "outline 103.00001,61 133,97 r0.75 w1.25 #66dcc5f5",
    "segment 202,34 202,54 w1 #c5686a8e",
    "segment 202,103 202,120 w1 #c5686a8e",
    "rect 187,54 217,103 r0.75 #5d1b1a20",
    "outline 187,54 217,103 r0.75 w1.25 #cb6c6d98",
    "circle 139,76 r5 #45a049d2",
    "circle 217,84 r6 #000000d2",
];

#[test]
fn the_default_preview_from_geometry() {
    let prims = preview_scene(BOX, &ChartStyle::default(), &light(), None);
    assert_golden(&prims, &DEFAULT);
}

/// Without its own ground the canvas wears the theme's, and the time grid
/// joins the price grid when it is on.
#[test]
fn an_unset_ground_takes_the_themes_and_the_time_grid_crosses_it() {
    let mut style = ChartStyle::default();
    style.canvas.background_enabled = false;
    style.canvas.time_grid_enabled = true;
    for (name, theme) in [
        ("dark", ResolvedTheme::bundled_dark().clone()),
        ("light", light()),
    ] {
        let lines = describe(&preview_scene(BOX, &style, &theme, None));
        let ground = match name {
            "dark" => "rect 10,20 310,132 r4 #0c0f16ff",
            _ => "rect 10,20 310,132 r4 #fffcf7ff",
        };
        let expected = [
            ground,
            "segment 10,48 310,48 w1 #1b202ba6",
            "segment 10,76 310,76 w1 #1b202ba6",
            "segment 10,104 310,104 w1 #1b202ba6",
            "segment 70,20 70,132 w1 #1b202ba6",
            "segment 130,20 130,132 w1 #1b202ba6",
            "segment 190,20 190,132 w1 #1b202ba6",
            "segment 250,20 250,132 w1 #1b202ba6",
        ];
        assert_eq!(lines[..8], expected, "{name}");
    }
}

/// On device pixels each candle is the time chart's own whole-pixel run,
/// on whole device pixels at every scale; the rest of the preview does not
/// move.
#[test]
fn pixel_candles_snap_at_each_scale() {
    let style = ChartStyle::default();
    let theme = light();
    let at_one = describe(&preview_scene(BOX, &style, &theme, Some(1.0)));
    assert_eq!(at_one[..12], DEFAULT[..12]);
    assert_eq!(
        at_one[12..],
        [
            "rect 118,37 119,61 r0 #63d6c0e6",
            "rect 118,97 119,118 r0 #63d6c0e6",
            "rect 105,62 132,96 r0 #0d4e4833",
            "rect 104,61 133,62 r0 #66dcc5f5",
            "rect 104,96 133,97 r0 #66dcc5f5",
            "rect 104,62 105,96 r0 #66dcc5f5",
            "rect 132,62 133,96 r0 #66dcc5f5",
            "rect 202,34 203,54 r0 #c5686a8e",
            "rect 202,103 203,120 r0 #c5686a8e",
            "rect 189,55 216,102 r0 #5d1b1a20",
            "rect 188,54 217,55 r0 #cb6c6d98",
            "rect 188,102 217,103 r0 #cb6c6d98",
            "rect 188,55 189,102 r0 #cb6c6d98",
            "rect 216,55 217,102 r0 #cb6c6d98",
            "circle 139,76 r5 #45a049d2",
            "circle 217,84 r6 #000000d2",
        ]
    );
    for ppp in [1.5_f32, 2.0] {
        let prims = preview_scene(BOX, &style, &theme, Some(ppp));
        assert_eq!(describe(&prims)[..12], DEFAULT[..12], "ppp {ppp}");
        let candles = &prims[12..prims.len() - 2];
        assert_eq!(candles.len(), 14, "ppp {ppp}");
        for prim in candles {
            let ScenePrim::Rect(bounds, _, _) = prim else {
                panic!("ppp {ppp}: {prim:?} is not a pixel run");
            };
            for edge in bounds {
                let device = edge * ppp;
                assert!(
                    (device - device.round()).abs() < 1e-3,
                    "ppp {ppp}: {bounds:?}"
                );
            }
        }
    }
}
