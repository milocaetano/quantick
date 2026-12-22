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
