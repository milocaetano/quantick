//! Golden paint lists of the paper overlay over fixed inputs: a plot 400 wide
//! and 300 tall whose tag band and axis both end at x 400, text measured at
//! half an em a character, and the desk's tag geometry (20 tall, 6 from the
//! band's edge, a 20 wide ✕). Each list is pinned prim by prim, in Dark and in
//! Light, where the levels wear their plates.
use super::*;
use quantick_appearance::scene::testkit::{FixedMeasure, assert_golden, describe};

const CHART: FlowRect = FlowRect {
    left: 0.0,
    top: 0.0,
    right: 400.0,
    bottom: 300.0,
};

/// The desk's geometry, restated: `paper` stands at this crate's rank, so the
/// goldens cannot link it.
const DESK: Desk = Desk {
    tag_height: 20.0,
    tag_gap: 6.0,
    tag_button: 20.0,
    tag_center: |y, top, bottom| y.clamp(top + 10.0, bottom - 10.0),
    close_button: |tag_right, center_y| FlowRect {
        left: tag_right - 6.0 - 20.0,
        top: center_y - 10.0,
        right: tag_right - 6.0,
        bottom: center_y + 10.0,
    },
    chip_y: |y, reserved, _, _| reserved.map_or(y, |row| row + 16.0),
    signed_figure: |word| {
        let word = word.trim();
        word.starts_with(['+', '-'])
            .then(|| word.parse().ok())
            .flatten()
    },
};

fn dark() -> ResolvedTheme {
    ResolvedTheme::default()
}

fn light() -> ResolvedTheme {
    ResolvedTheme::parse(quantick_appearance::LIGHT).expect("the bundled light theme parses")
}

/// The prims `paint` emits over the test plot in `theme`, the pointer at
/// `pointer`.
fn scene(
    theme: &ResolvedTheme,
    pointer: Option<[f32; 2]>,
    paint: impl FnOnce(&mut PaperScene<'_>, &ResolvedTheme),
) -> Vec<ScenePrim> {
    let frame = PaperFrame {
        chart: CHART,
        tag_right: 400.0,
        axis_x: 400.0,
        inside: false,
        reserved_chip_y: None,
        pointer,
    };
    let mut scene = PaperScene::new(theme, &FixedMeasure, DESK, frame);
    paint(&mut scene, theme);
    scene.finish()
}

/// A working buy limit at y 100: its dashed line, its gutter chip and its
/// open tag with a ✕, the pointer away from the ✕.
fn working_order(theme: &ResolvedTheme, pointer: [f32; 2]) -> Vec<ScenePrim> {
    scene(theme, Some(pointer), |scene, theme| {
        let accent = theme.color(Token::Accent);
        scene.level_line(100.0, accent, true, LINE_WIDTH_PX, false, false);
        scene.gutter_chip(100.0, accent, "90");
        scene.chip_tag(100.0, accent, "BUY LMT 1", true, false);
    })
}

#[test]
fn a_dark_working_order_keeps_the_accent_and_the_chip_ink() {
    assert_golden(
        &working_order(&dark(), [10.0, 10.0]),
        &[
            "dashed 0,100 400,100 w1 #8ab4f8ff 4/4",
            "rect 403,93.5 420,106.5 r2 #8ab4f8ff",
            "text \"90\" 406,100 Left Monospace@11 #0e121aff",
            "polygon 394,100 400,95.5 400,104.5 #8ab4f8ff",
            "rect 312.5,90 394,110 r3 #8ab4f8ff",
            "text \"BUY LMT 1\" 318.5,100 Left Monospace@11 #0e121aff",
            "text \"×\" 384,100 Centre Monospace@11 #0e121aff",
            "segment 374,94 374,106 w1 #05070c5a",
        ],
    );
}

/// Light lays the order plate under the line, the chip and the tag, and its
/// ✕ rests dimmed until the pointer reaches it.
#[test]
fn a_light_working_order_wears_its_plate_and_dims_its_cross_at_rest() {
    assert_golden(
        &working_order(&light(), [10.0, 10.0]),
        &[
            "dashed 0,100 400,100 w1 #15191eff 4/4",
            "rect 403,93.5 420,106.5 r2 #15191eff",
            "text \"90\" 406,100 Left Monospace@11 #ffffffff",
            "polygon 394,100 400,95.5 400,104.5 #15191eff",
            "rect 312.5,90 394,110 r3 #15191eff",
            "spans \"BUY \":#ffffffff \"LMT \":#ffffffff \"1\":#ffffffff 318.5,100 Left Monospace@11",
            "text \"×\" 384,100 Centre Monospace@11 #cacaca96",
            "segment 374,94 374,106 w1 #a0a0a05a",
        ],
    );
    let lit = working_order(&light(), [384.0, 100.0]);
    let glyph = describe(&lit)
        .into_iter()
        .find(|line| line.contains("\"×\""))
        .expect("a cross");
    assert_eq!(glyph, r#"text "×" 384,100 Centre Monospace@11 #ffffffff"#);
}

/// The position's card: a rail in the side colour, the side words, the
/// points with their signed figure inked by its sign, and a ✕.
#[test]
fn the_position_tag_is_a_card_with_its_side_rail_and_signed_points() {
    for (theme, expected) in [
        (
            dark(),
            &[
                "segment 0,150 400,150 w1.5 #26a69aff",
                "rect 248.5,140 394,160 r3 #10141dff",
                "outline 248.5,140 394,160 r3 w1 #2e3648ff",
                "plate 249.5,141 252.5,159 r[2.0, 0.0, 2.0, 0.0] #26a69aff",
                "text \"SIM LONG 2\" 257.5,150 Left Monospace@11 #26a69aff",
                "spans \"+12.5 \":#26a69aff \"pts\":#26a69aff 318.5,150 Left Monospace@11",
                "text \"×\" 384,150 Centre Monospace@11 #96a0afff",
                "segment 374,143 374,157 w1 #2e3648ff",
            ][..],
        ),
        (
            light(),
            &[
                "segment 0,150 400,150 w1.5 #15191eff",
                "rect 248.5,140 394,160 r3 #15191eff",
                "outline 248.5,140 394,160 r3 w1 #15191eff",
                "plate 249.5,141 252.5,159 r[2.0, 0.0, 2.0, 0.0] #22c55eff",
                "text \"SIM LONG 2\" 257.5,150 Left Monospace@11 #ffffffff",
                "spans \"+12.5 \":#22c55eff \"pts\":#ffffffff 318.5,150 Left Monospace@11",
                "text \"×\" 384,150 Centre Monospace@11 #cacaca96",
                "segment 374,143 374,157 w1 #a0a0a05a",
            ][..],
        ),
    ] {
        let prims = scene(&theme, Some([10.0, 10.0]), |scene, theme| {
            let buy = theme.color(Token::Buy);
            scene.level_line(150.0, buy, false, POSITION_LINE_WIDTH_PX, false, false);
            let gain = theme.color(Token::Buy);
            let rect = scene.position_tag(150.0, buy, "SIM LONG 2", Some(("+12.5 pts", gain)));
            assert_eq!(
                [rect.left, rect.top, rect.right, rect.bottom],
                [248.5, 140.0, 394.0, 160.0],
                "the hover zone is the card"
            );
        });
        assert_golden(&prims, expected);
    }
}

/// A pending take profit and stop are outlined in their sides' tag colours
/// on a light chart, so the two ghosts never look alike; Dark outlines them
/// in the side colours.
#[test]
fn ghost_legs_tell_take_profit_from_stop() {
    for (theme, expected) in [
        (
            dark(),
            &[
                "rect 360,50 394,70 r3 #10141dff",
                "outline 360,50 394,70 r3 w1 #26a69aff",
                "text \"TP 2\" 366,60 Left Monospace@11 #26a69aff",
                "rect 360,190 394,210 r3 #10141dff",
                "outline 360,190 394,210 r3 w1 #ef5350ff",
                "text \"SL 2\" 366,200 Left Monospace@11 #ef5350ff",
            ][..],
        ),
        (
            light(),
            &[
                "rect 360,50 394,70 r3 #f7f7f7ff",
                "outline 360,50 394,70 r3 w1 #1a8743ff",
                "text \"TP 2\" 366,60 Left Monospace@11 #15191eff",
                "rect 360,190 394,210 r3 #f7f7f7ff",
                "outline 360,190 394,210 r3 w1 #d1403aff",
                "text \"SL 2\" 366,200 Left Monospace@11 #15191eff",
            ][..],
        ),
    ] {
        let prims = scene(&theme, None, |scene, theme| {
            scene.chip_tag(60.0, theme.color(Token::Buy), "TP 2", false, true);
            scene.chip_tag(200.0, theme.color(Token::Sell), "SL 2", false, true);
        });
        assert_golden(&prims, expected);
    }
}

/// Hover thickens a line; a drag thickens it further over the halo.
#[test]
fn a_held_line_thickens_over_its_halo() {
    let prims = scene(&dark(), None, |scene, theme| {
        let sell = theme.color(Token::Sell);
        scene.level_line(50.0, sell, true, LINE_WIDTH_PX, true, false);
        scene.level_line(80.0, sell, false, LINE_WIDTH_PX, false, true);
    });
    assert_golden(
        &prims,
        &[
            "dashed 0,50 400,50 w1.5 #ef5350ff 4/4",
            "segment 0,80 400,80 w5.5 #28282828",
            "segment 0,80 400,80 w2 #ef5350ff",
        ],
    );
}

/// The SL and TP handles: quiet at rest, in the leg's colour under the
/// pointer.
#[test]
fn a_bracket_handle_answers_the_pointer() {
    let handle = FlowRect {
        left: 374.0,
        top: 100.0,
        right: 394.0,
        bottom: 114.0,
    };
    let prims = scene(&dark(), Some([380.0, 105.0]), |scene, theme| {
        scene.bracket_handle(handle, "SL", theme.color(Token::Sell));
        let away = FlowRect {
            top: 200.0,
            bottom: 214.0,
            ..handle
        };
        scene.bracket_handle(away, "TP", theme.color(Token::Buy));
    });
    assert_golden(
        &prims,
        &[
            "rect 374,100 394,114 r3 #232936ff",
            "outline 374,100 394,114 r3 w1 #ef5350ff",
            "text \"SL\" 384,107 Centre Monospace@9 #d2dae2ff",
            "rect 374,200 394,214 r3 #232936ff",
            "outline 374,200 394,214 r3 w1 #2e3648ff",
            "text \"TP\" 384,207 Centre Monospace@9 #96a0afff",
        ],
    );
}

/// The aim: its dashed line, its price chip and its label plate. Dark fills
/// the label in the side colour; Light lays the paper plate, edged dashed
/// because nothing is sent, over a chip filled in the side's tag colour.
#[test]
fn the_aim_fills_its_label_in_dark_and_lays_the_dashed_paper_plate_in_light() {
    let label = FlowRect {
        left: 200.0,
        top: 90.0,
        right: 260.0,
        bottom: 110.0,
    };
    for (theme, expected) in [
        (
            dark(),
            &[
                "dashed 190,100 400,100 w1.5 #26a69aff 4/4",
                "rect 403,93.5 420,106.5 r2 #26a69aff",
                "text \"90\" 406,100 Left Monospace@11 #0e121aff",
                "polygon 394,100 400,95.5 400,104.5 #26a69aff",
                "rect 200,90 260,110 r3 #26a69aff",
                "text \"BUY 1\" 230,100 Centre Monospace@11 #0e121aff",
                "text \"roll the wheel for a stop and target\" 230,113 TopCentre Body@10 #8692a4ff",
            ][..],
        ),
        (
            light(),
            &[
                "dashed 190,100 400,100 w1.5 #15191eff 4/4",
                "rect 403,93.5 420,106.5 r2 #1a8743ff",
                "text \"90\" 406,100 Left Monospace@11 #ffffffff",
                "polygon 394,100 400,95.5 400,104.5 #1a8743ff",
                "rect 200,90 260,110 r3 #f7f7f7ff",
                "dashed 200,90 260,90 260,110 200,110 200,90 w1 #1a8743ff 3/2",
                "text \"BUY 1\" 230,100 Centre Monospace@11 #202020ff",
                "text \"roll the wheel for a stop and target\" 230,113 TopCentre Body@10 #555555ff",
            ][..],
        ),
    ] {
        let prims = scene(&theme, Some([190.0, 100.0]), |scene, theme| {
            let buy = theme.color(Token::Buy);
            scene.aim([190.0, 400.0], (label, "BUY 1"), buy, (Some(100.0), "90"));
            scene.wheel_hint(label);
        });
        assert_golden(&prims, expected);
    }
}

/// On a side that does not reach the aimed price the label still stands, whole,
/// and nothing else does.
#[test]
fn an_aim_without_a_row_keeps_its_label_alone() {
    let label = FlowRect {
        left: 200.0,
        top: 90.0,
        right: 260.0,
        bottom: 110.0,
    };
    for (theme, expected) in [
        (
            dark(),
            &[
                "rect 200,90 260,110 r3 #26a69aff",
                "text \"BUY 1\" 230,100 Centre Monospace@11 #0e121aff",
            ][..],
        ),
        (
            light(),
            &[
                "rect 200,90 260,110 r3 #f7f7f7ff",
                "dashed 200,90 260,90 260,110 200,110 200,90 w1 #1a8743ff 3/2",
                "text \"BUY 1\" 230,100 Centre Monospace@11 #202020ff",
            ][..],
        ),
    ] {
        let prims = scene(&theme, None, |scene, theme| {
            let buy = theme.color(Token::Buy);
            scene.aim([190.0, 400.0], (label, "BUY 1"), buy, (None, "90"));
        });
        assert_golden(&prims, expected);
    }
}

/// Another pane's echo of the aim: a long-dashed faded line and a hollow
/// chip, no label.
#[test]
fn the_aim_echo_is_a_long_dash_and_a_hollow_chip() {
    let prims = scene(&dark(), None, |scene, theme| {
        scene.aim_echo(CHART, 120.0, theme.color(Token::Sell), "88");
    });
    assert_golden(
        &prims,
        &[
            "dashed 0,120 400,120 w1.5 #cb4744d9 12/4",
            "plate 403,113.5 420,126.5 r[2.0, 2.0, 2.0, 2.0] #131722ff w1 #ef5350ff",
            "text \"88\" 406,120 Left Monospace@11 #ef5350ff",
            "polygon 394,120 400,115.5 400,124.5 #ef5350ff",
        ],
    );
}

/// The armed placement's hint sits bottom-left; a chip dodged off its line
/// keeps its notch at the line's own row.
#[test]
fn the_armed_hint_sits_bottom_left_and_a_dodged_chip_keeps_its_notch() {
    let frame = PaperFrame {
        chart: CHART,
        tag_right: 400.0,
        axis_x: 400.0,
        inside: false,
        reserved_chip_y: Some(100.0),
        pointer: None,
    };
    let theme = dark();
    let mut scene = PaperScene::new(&theme, &FixedMeasure, DESK, frame);
    scene.armed_hint("click a price");
    scene.level_chip(100.0, theme.color(Token::Accent), "90", LevelState::Moving);
    assert_eq!(scene.chip_rows(), [116.0], "the row it was dodged to");
    let undodged = PaperFrame {
        reserved_chip_y: None,
        ..frame
    };
    let mut low = PaperScene::new(&theme, &FixedMeasure, DESK, undodged);
    low.gutter_chip(CHART.bottom, theme.color(Token::Accent), "80");
    let whole = CHART.bottom - 11.0 / 2.0 - 1.0;
    assert_eq!(low.chip_rows(), [whole], "never into the time row");
    assert_golden(
        &scene.finish(),
        &[
            "text \"click a price\" 8,292 BottomLeft Body@12 #8ab4f8ff",
            "rect 403,109.5 420,122.5 r2 #8ab4f8ff",
            "text \"90\" 406,116 Left Monospace@11 #0e121aff",
            "polygon 394,100 400,95.5 400,104.5 #8ab4f8ff",
        ],
    );
}

/// Beside a closed price axis a level is an arrow on the strip, whatever its state
/// and whatever row is reserved. Only the aim, which has no tag to say its price,
/// keeps an outlined chip that ends at the strip.
#[test]
fn a_level_beside_a_closed_axis_is_an_arrow_and_the_aim_a_chip() {
    let frame = PaperFrame {
        chart: CHART,
        tag_right: 340.0,
        axis_x: 400.0,
        inside: true,
        reserved_chip_y: Some(102.0),
        pointer: None,
    };
    let theme = dark();
    let accent = theme.color(Token::Accent);
    for state in [LevelState::Resting, LevelState::Pending, LevelState::Moving] {
        let mut scene = PaperScene::new(&theme, &FixedMeasure, DESK, frame);
        scene.level_chip(100.0, accent, "90", state);
        assert_golden(
            &scene.finish(),
            &["polygon 401,100 405,93.5 410,93.5 410,106.5 405,106.5 #8ab4f8ff"],
        );
    }
    let mut scene = PaperScene::new(&theme, &FixedMeasure, DESK, frame);
    scene.level_chip(100.0, accent, "90", LevelState::Aimed);
    assert_golden(
        &scene.finish(),
        &[
            "plate 383,93.5 400,106.5 r[2.0, 2.0, 2.0, 2.0] #131722ff w1 #8ab4f8ff",
            "text \"90\" 386,100 Left Monospace@11 #8ab4f8ff",
        ],
    );
}

/// A closed axis's own numbers stand aside where an order's chip stands.
#[test]
fn a_chip_beside_a_closed_axis_hides_the_number_it_would_cut() {
    use crate::axis_scene::{PriceAxis, strip_numbers};
    let scale = crate::geometry::PriceScale::from_range(80.0, 120.0, 0.0, 300.0);
    let scale = scale.with_tag_room(-60.0);
    let theme = dark();
    let frame = PaperFrame {
        chart: CHART,
        tag_right: 340.0,
        axis_x: 400.0,
        inside: true,
        reserved_chip_y: None,
        pointer: None,
    };
    let mut scene = PaperScene::new(&theme, &FixedMeasure, DESK, frame);
    scene.gutter_chip(scale.y(100.0) + 4.0, theme.color(Token::Accent), "99.5");
    let axis = PriceAxis {
        chart: CHART,
        axis_x: 400.0,
        scale: &scale,
    };
    let rows = |claims: &[f32]| {
        let ground = theme.color(Token::Canvas);
        let claims = claims.iter().copied();
        let prims = strip_numbers(&axis, ground, &theme, claims, &FixedMeasure);
        let texts = prims.into_iter().filter_map(|prim| match prim {
            ScenePrim::Text(run) => Some(run.at[1]),
            _ => None,
        });
        texts.collect::<Vec<_>>()
    };
    let (mut all, kept) = (rows(&[]), rows(scene.chip_rows()));
    assert!(all.contains(&scale.y(100.0)), "{all:?}");
    all.retain(|&y| y != scale.y(100.0));
    assert_eq!(kept, all, "that number and no other");
}
