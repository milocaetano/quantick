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

/// The corner button is offered only under the pointer, presses the row that
/// changes the chart's size, and stands in the corner beside the time row and
/// under the plot, beside an open price axis or a closed one: never on a time
/// label, an order's tag or its cancel mark. A price tag that hangs from the
/// plot's last row into that corner takes the button away.
#[test]
fn the_corner_button_gives_way_to_every_tag() {
    let preset = quantick_workspace::canvas::preset("time+flow").expect("a shipped preset");
    let mut state = CanvasState::from_preset(preset);
    let slot = state.panes()[0].0;
    let pane = [10.0, 20.0, 810.0, 620.0];
    let plot_foot = 598.0;
    let row = |right: f32| PixelRect {
        left: 10.0,
        top: plot_foot,
        right,
        bottom: 620.0,
    };
    let crosses =
        |a: [f32; 4], b: [f32; 4]| a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1];
    // The axis, its time row's end and where its price tags stand.
    for (axis, time_right, tags) in [
        ("open", 746.0, [752.0, 798.0]),
        ("narrow", 775.0, [778.0, 810.0]),
        ("closed", 788.0, [756.0, 805.0]),
    ] {
        let time = row(time_right);
        let offer = |over| corner_button(pane, time, over, slot, &state);
        assert_eq!(offer(false), None, "{axis}: the pointer is elsewhere");
        let button = offer(true).expect(axis);
        assert_eq!(button.cell, [time_right, plot_foot, 810.0, 620.0], "{axis}");
        assert_eq!(button.item, PaneMenuItem::Maximize, "{axis}");
        let labels = [time.left, time.top, time.right, time.bottom];
        assert!(!crosses(button.cell, labels), "{axis}: the time labels");
        // Tags of one and of two lines, down the plot to a price on its last row.
        for height in [16.0, 29.0] {
            for y in 0..=30 {
                let top = plot_foot - y as f32 - 8.0;
                let tag = [tags[0], top, tags[1], top + height];
                let covered = crosses(button.cell, tag);
                assert_eq!(button.gives_way(tag), covered, "{axis}: {tag:?}");
            }
        }
        // An order's tag and its cancel mark stay inside the plot, so the button
        // stands, and a press on them is never the button's.
        let order = [600.0, plot_foot - 20.0, 810.0, plot_foot];
        assert!(!crosses(button.cell, order) && !button.gives_way(order));
        let background = [time_right, 20.0, 810.0, 620.0];
        assert!(!button.gives_way(background), "{axis}: the axis's ground");
    }
    let full = corner_button(pane, row(805.0), true, slot, &state);
    assert_eq!(full, None, "no corner left free, no button");
    (state.maximize(slot)).expect("a docked chart fills the canvas");
    let restore = corner_button(pane, row(746.0), true, slot, &state);
    assert_eq!(restore.expect("maximized").item, PaneMenuItem::Restore);
}
