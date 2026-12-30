//! Golden paint lists for the pane options ⋯ door, menu rows, separator and
//! minimized chart strips.
use quantick_appearance::Token;
use quantick_appearance::scene::testkit::{FixedMeasure, assert_golden};

use super::*;

#[test]
fn menu_button_adds_hover_patch_only_when_highlighted() {
    let rect = [200.0, 4.0, 224.0, 28.0];
    assert_golden(
        &menu_button(rect, false, "...", Token::TextMuted.into()),
        &["fixed \"...\" 212,16 Centre Proportional@15 TextMuted*1"],
    );
    assert_golden(
        &menu_button(rect, true, "...", Token::TextMuted.into()),
        &[
            "rect 200,4 224,28 r4 HoverFill*1",
            "fixed \"...\" 212,16 Centre Proportional@15 TextMuted*1",
        ],
    );
}

#[test]
fn separator_and_rows_paint_expected_inks() {
    assert_golden(
        &[separator([0.0, 10.0, 190.0, 19.0])],
        &["segment 0,14.5 190,14.5 w0.5 Border*1"],
    );
    assert_golden(
        &menu_row([0.0, 0.0, 190.0, 26.0], true, "-", "Minimize", false, true),
        &[
            "rect 0,0 190,26 r4 HoverFill*1",
            "fixed \"-\" 18,13 Centre Proportional@13 TextMuted*1",
            "fixed \"Minimize\" 34,13 Left Proportional@13 TextPrimary*1",
        ],
    );
    assert_golden(
        &menu_row([0.0, 26.0, 190.0, 52.0], false, "x", "Remove", true, true),
        &[
            "fixed \"x\" 18,39 Centre Proportional@13 Sell*1",
            "fixed \"Remove\" 34,39 Left Proportional@13 Sell*1",
        ],
    );
    assert_golden(
        &menu_row([0.0, 26.0, 190.0, 52.0], false, "x", "Remove", true, false),
        &[
            "fixed \"x\" 18,39 Centre Proportional@13 WidgetError*1",
            "fixed \"Remove\" 34,39 Left Proportional@13 WidgetError*1",
        ],
    );
}

#[test]
fn minimized_strip_rotates_name_when_tall_and_lays_it_flat_when_wide() {
    // FixedMeasure: "BTC" (3 chars) at 12.0 -> w = 18.0, h = 12.0
    let tall = minimized_strip(
        [0.0, 0.0, 28.0, 200.0],
        true,
        ">>",
        "BTC",
        1.0,
        &FixedMeasure,
    );
    assert_golden(
        &tall,
        &[
            "rect 0,0 28,200 r0 Chrome*1",
            "segment 27.5,0 27.5,200 w1 Border*1",
            "rect 2,2 26,26 r4 HoverFill*1",
            "fixed \">>\" 14,14 Centre Proportional@13 TextPrimary*1",
            &format!(
                "rotated(fixed \"BTC\" 8,58 TopLeft Proportional@12 TextMuted*1) {}",
                -std::f32::consts::FRAC_PI_2
            ),
        ],
    );

    let flat = minimized_strip(
        [0.0, 0.0, 240.0, 28.0],
        false,
        ">>",
        "BTC",
        1.0,
        &FixedMeasure,
    );
    assert_golden(
        &flat,
        &[
            "rect 0,0 240,28 r0 Chrome*1",
            "segment 0,27.5 240,27.5 w1 Border*1",
            "fixed \">>\" 14,14 Centre Proportional@13 TextPrimary*1",
            "fixed \"BTC\" 40,8 TopLeft Proportional@12 TextMuted*1",
        ],
    );
}

/// The row that opens every folded chart stands under a 1 px rule.
#[test]
fn the_row_that_opens_all_is_ruled_off() {
    let at = [10.0, 20.0, 130.0, 50.0];
    let rule = ScenePrim::Rect([10.0, 20.0, 130.0, 21.0], 0.0, Token::Border.into());
    assert!(fold_row(at, true, "Open all", true).contains(&rule));
    assert!(!fold_row(at, true, "Time", false).contains(&rule));
}

/// The list of folded charts hangs into the canvas from whichever edge its
/// handle stands on.
#[test]
fn the_list_hangs_into_the_canvas_from_every_edge() {
    let canvas = [44.0, 80.0, 1464.0, 872.0];
    for (handle, at, align) in [
        ([45.0, 450.0, 59.0, 486.0], [67.0, 468.0], Align::Left),
        (
            [1449.0, 819.0, 1463.0, 839.0],
            [1441.0, 829.0],
            Align::Right,
        ),
        ([700.0, 81.0, 736.0, 95.0], [718.0, 103.0], Align::TopCentre),
        (
            [700.0, 837.0, 736.0, 851.0],
            [718.0, 829.0],
            Align::BottomCentre,
        ),
    ] {
        assert_eq!(fold_list_at(handle, canvas, 160.0), (at, align));
    }
}

const PANE: [f32; 4] = [10.0, 20.0, 810.0, 620.0];
const PLOT_FOOT: f32 = 596.0;

/// The time row of [`PANE`] ending at `right`.
fn time_row(right: f32) -> PixelRect {
    PixelRect {
        left: PANE[0],
        top: PLOT_FOOT,
        right,
        bottom: PANE[3],
    }
}

fn split() -> (CanvasState, PaneSlot) {
    let preset = quantick_workspace::canvas::preset("time+flow").expect("a shipped preset");
    let state = CanvasState::from_preset(preset);
    let slot = state.panes()[0].0;
    (state, slot)
}

/// The box every prim of `prims` stands in.
fn hull(prims: &[ScenePrim]) -> [f32; 4] {
    let boxes = prims.iter().map(|prim| match prim {
        ScenePrim::Rect(bounds, ..) | ScenePrim::Plate(bounds, ..) => *bounds,
        other => panic!("plain boxes only: {other:?}"),
    });
    let join = |a: [f32; 4], b: [f32; 4]| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    };
    boxes.reduce(join).expect("something painted")
}

fn crosses(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

/// The corner button is offered only under the pointer and presses the row that
/// changes the chart's size. Its plate stands on one spot, five points in from
/// the pane's edge and on the time labels' row, whatever is beside it: a time
/// chart's axis open or closed, or an order flow's. No time label and no price
/// tag, down to a price on the plot's last row, shares a pixel with it.
#[test]
fn the_corner_button_stands_on_one_spot_clear_of_labels_and_tags() {
    use quantick_chart::axis_scene::{AxisLevel, PriceAxis, level_tags};
    use quantick_chart::flow_geometry::FlowRect;
    use quantick_chart::price_view::PriceView;
    let (mut state, slot) = split();
    // Where the time row ends beside each axis, and whether the axis is open.
    for (axis, time_right, open) in [
        ("time chart, open", 746.0, true),
        ("order flow, open", 700.0, true),
        ("closed", PANE[2] - CORNER_PX, false),
    ] {
        let time = time_row(time_right);
        let offer = |over| corner_button(PANE, time, over, slot, &state);
        assert_eq!(offer(false), None, "{axis}: the pointer is elsewhere");
        let button = offer(true).expect(axis);
        assert_eq!(button.item, PaneMenuItem::Maximize, "{axis}");
        assert_eq!(button.cell, [780.0, PLOT_FOOT, 810.0, 620.0], "{axis}");
        let plate = hull(&button.prims(false, false, 1.0));
        assert_eq!(plate, [783.0, 598.0, 805.0, 616.0], "{axis}");
        let labels = [time.left, time.top, time.right, time.bottom];
        assert!(!crosses(button.cell, labels), "{axis}: the time labels");

        let mut view = PriceView::default();
        view.set_axis_open(open);
        view.measure_inside_tags(&quantick_appearance::AxisMetrics::default());
        let scale = view.scale((100.0, 110.0), PANE[1], PLOT_FOOT);
        let axis_x = if open { time_right } else { PANE[2] - 5.0 };
        let price_axis = PriceAxis {
            chart: FlowRect {
                left: PANE[0],
                top: PANE[1],
                right: axis_x,
                bottom: PLOT_FOOT,
            },
            axis_x,
            scale: &scale,
        };
        for above in 0..=20 {
            let y = PLOT_FOOT - above as f32;
            let level = AxisLevel {
                y,
                price: scale.price_at(y),
                color: quantick_appearance::PremultipliedRgba::from_rgb(240, 180, 60),
            };
            let theme = quantick_appearance::ResolvedTheme::default();
            let tag = level_tags(&price_axis, [level], &theme, &FixedMeasure);
            let tag = hull(&tag[..1]);
            assert!(!crosses(button.cell, tag), "{axis}: {tag:?} {above} up");
        }
    }
    let full = corner_button(PANE, time_row(805.0), true, slot, &state);
    assert_eq!(full, None, "no corner left free, no button");
    let maximize = corner_button(PANE, time_row(746.0), true, slot, &state).expect("docked");
    assert_eq!(maximize.tooltip("F11"), "Maximize (F11)");
    (state.maximize(slot)).expect("a docked chart fills the canvas");
    let restore = corner_button(PANE, time_row(746.0), true, slot, &state).expect("maximized");
    assert_eq!(restore.item, PaneMenuItem::Restore);
    assert_eq!(restore.tooltip("F11"), "Restore size (F11)");
}

/// On any screen the plate and its brackets stand on whole device pixels, with
/// as much plate on one side of the brackets as on the other.
#[test]
fn the_corner_button_is_sharp_and_even_at_every_scale() {
    let (mut state, slot) = split();
    for item in [PaneMenuItem::Maximize, PaneMenuItem::Restore] {
        if item == PaneMenuItem::Restore {
            (state.maximize(slot)).expect("a docked chart fills the canvas");
        }
        let button = corner_button(PANE, time_row(746.0), true, slot, &state).expect("offered");
        assert_eq!(button.item, item);
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            let prims = button.prims(false, false, scale);
            assert_eq!(prims.len(), 9, "a plate and two arms a corner");
            let pixels = |bounds: [f32; 4]| bounds.map(|at| at * scale);
            for prim in &prims {
                for at in pixels(hull(std::slice::from_ref(prim))) {
                    assert!((at - at.round()).abs() < 1e-3, "{item:?} at {scale}: {at}");
                }
            }
            let (plate, glyph) = (pixels(hull(&prims[..1])), pixels(hull(&prims[1..])));
            let gap = |side: usize| (glyph[side] - plate[side]).abs();
            assert!((gap(0) - gap(2)).abs() < 1e-3, "{item:?} at {scale}");
            assert!((gap(1) - gap(3)).abs() < 1e-3, "{item:?} at {scale}");
            assert!(gap(1) >= 2.0, "{item:?} at {scale}: {plate:?} {glyph:?}");
        }
    }
}

/// The brackets read on their plate at rest, under the pointer and pressed, in
/// both themes, and each state looks its own.
#[test]
fn the_corner_button_reads_in_both_themes() {
    use quantick_appearance::contrast::contrast_ratio;
    use quantick_appearance::{LIGHT, ResolvedTheme};
    let (state, slot) = split();
    let button = corner_button(PANE, time_row(746.0), true, slot, &state).expect("offered");
    let looks = [(false, false), (true, false), (true, true)];
    let painted = looks.map(|(hovered, pressed)| button.prims(hovered, pressed, 1.0));
    let token = |prim: &ScenePrim| match prim {
        ScenePrim::Rect(_, _, Ink::Token(token, _)) => *token,
        other => panic!("a themed box: {other:?}"),
    };
    for (look, first) in painted
        .iter()
        .zip([Token::TagBg, Token::Accent, Token::Accent])
    {
        assert_eq!(token(&look[0]), first);
        let [.., plate, _, _, _, _, _, _, _, bracket] = &look[..] else {
            panic!("a plate under eight arms: {look:?}");
        };
        for theme in [
            ResolvedTheme::default(),
            ResolvedTheme::parse(LIGHT).expect("the bundled light theme"),
        ] {
            let ratio = contrast_ratio(theme.color(token(plate)), theme.color(token(bracket)));
            assert!(ratio >= 4.5, "{first:?}, dark {}: {ratio}", theme.dark);
        }
    }
}

/// Beside a closed axis the last price stands in the time row next to the button:
/// one row, one height, and never a shared pixel, on any screen.
#[test]
fn the_last_price_in_the_time_row_lines_up_with_the_corner_button() {
    use quantick_chart::price_tag::RowChip;
    let (state, slot) = split();
    let time = time_row(PANE[2] - CORNER_PX);
    let button = corner_button(PANE, time, true, slot, &state).expect("offered");
    let theme = quantick_appearance::ResolvedTheme::default();
    let inks = [Token::Buy, Token::ChipInk].map(|token| theme.color(token));
    let row = quantick_chart::flow_geometry::FlowRect {
        left: PANE[0],
        top: time.top,
        right: PANE[2],
        bottom: time.bottom,
    };
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
        let text = ("179725".to_owned(), Some("00:40".to_owned()));
        let chip = RowChip::in_row(row, text, inks, scale, &FixedMeasure).expect("room");
        let plate = hull(&button.prims(false, false, scale));
        assert!(chip.bounds[2] <= button.cell[0], "at {scale}: {chip:?}");
        for side in [1, 3] {
            assert!((chip.bounds[side] - plate[side]).abs() < 1e-3, "at {scale}");
        }
    }
}
