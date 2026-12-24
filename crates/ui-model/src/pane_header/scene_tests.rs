//! Golden paint lists for pane header chrome: strip rule, indicators button,
//! flow band backdrop & mark, side plates, caret selectors, bare keys, the
//! size's floating value pill, layer hover patch, and Trail/Tape side segments.
use quantick_appearance::Token;
use quantick_appearance::scene::testkit::{FixedMeasure, assert_golden};
use quantick_chart::pane_header::{CapsuleSide, FlowHeaderState, SideSegment};
use quantick_orderflow::{LaneSide, LiveLaneStyle};

use super::*;

#[test]
fn rule_and_flow_band_backdrop_pin_geometry() {
    assert_golden(
        &[rule([0.0, 0.0, 500.0, 28.0])],
        &["segment 0,28 500,28 w1 Border*1"],
    );
    assert_golden(
        &flow_band_backdrop([0.0, 0.0, 500.0, 28.0]),
        &[
            "rect 0,0 500,28 r0 FlowBand*1",
            "segment 0,27.5 500,27.5 w1 FlowBandRule*1",
        ],
    );
}

#[test]
fn indicators_button_and_width_reflect_hover_and_words() {
    // FixedMeasure: "ƒx" = 2 chars @ 12 -> w=12; "Indicators" = 10 chars @ 12 -> w=60, +5 gap
    assert_eq!(indicators_width(false, &FixedMeasure), 26.0);
    assert_eq!(indicators_width(true, &FixedMeasure), 91.0);

    let prims = indicators_button([10.0, 2.0, 101.0, 24.0], true, true, &FixedMeasure);
    assert_eq!(prims.len(), 2);
    assert_eq!(
        prims[0],
        ScenePrim::Rect(
            [10.0, 2.0, 101.0, 24.0],
            HOVER_ROUNDING,
            Token::BareHover.into()
        )
    );
    match &prims[1] {
        ScenePrim::Spans(spans) => {
            assert_eq!(spans.runs.len(), 2);
            assert!(spans.runs[0].italics);
            assert_eq!(spans.runs[1].leading_space, 5.0);
            assert_eq!(spans.runs[1].ink, Token::TextPrimary.into());
        }
        other => panic!("expected Spans, got {other:?}"),
    }
}

#[test]
fn mark_and_side_plate_carry_letter_spacing_and_outline() {
    let size = mark_size("FLOW", &FixedMeasure);
    let prims = mark_prims(10.0, 14.0, "FLOW", size);
    match &prims[0] {
        ScenePrim::Spans(spans) => {
            assert_eq!(spans.runs[0].text, "FLOW");
            assert_eq!(spans.runs[0].letter_spacing, 1.38);
        }
        other => panic!("expected Spans, got {other:?}"),
    }
    assert!(matches!(prims[1], ScenePrim::Segment(_, _)));

    let plate = side_plate([8.0, 4.0, 56.0, 22.0], CapsuleSide::Candles);
    assert_golden(
        &[plate[0].clone()],
        &["plate 8,4 56,22 r[3.0, 3.0, 3.0, 3.0] Inset*1 w1 Border*1"],
    );
    match &plate[1] {
        ScenePrim::Spans(spans) => {
            assert_eq!(spans.at, [14.0, 6.0]);
            assert_eq!(spans.runs[0].text, "TRAIL");
            assert_eq!(spans.runs[0].letter_spacing, 1.0);
        }
        other => panic!("expected Spans, got {other:?}"),
    }
}

#[test]
fn bars_control_double_strikes_at_rest_and_single_strikes_while_rebuilding() {
    let rest = bars_control(
        [0.0, 0.0, 80.0, 24.0],
        [4.0, 2.0],
        false,
        false,
        "5m",
        "v",
        true,
    );
    assert_eq!(rest.len(), 2);
    let rebuilding = bars_control(
        [0.0, 0.0, 80.0, 24.0],
        [4.0, 2.0],
        true,
        true,
        "5m",
        "v",
        false,
    );
    assert_eq!(rebuilding.len(), 2);
    assert_eq!(
        rebuilding[0],
        ScenePrim::Rect(
            [0.0, 0.0, 80.0, 24.0],
            HOVER_ROUNDING,
            Token::BareHover.into()
        )
    );
}

#[test]
fn bare_key_emits_well_and_centred_glyph() {
    let prims = bare_key([100.0, 4.0, 124.0, 26.0], "B", true, false, false, 1.0);
    assert_golden(
        &prims,
        &[
            "rect 100,4 124,26 r3 FlowKeyDown*1",
            "segment 103,5.5 121,5.5 w1 FlowKeyDownShade*1",
            "text \"B\" 112,15 Centre Body@14 FlowKeyUpInk*1",
        ],
    );
}

#[test]
fn the_band_ends_on_the_lamp_then_the_gear_and_each_press_asks_for_its_flip() {
    let keys: Vec<BandKey> = band_keys(true, Some(false)).collect();
    assert_eq!(keys.len(), 2);
    let (lamp, gear) = (keys[0], keys[1]);
    assert_eq!(lamp.control, PanelControl::Lights);
    assert_eq!(
        (lamp.name, lamp.lit, lamp.sunk),
        (LIGHTS_NAME, false, false)
    );
    assert_eq!(lamp.press, HeaderIntent::SetLights(true));
    assert_eq!(gear.control, PanelControl::Gear);
    assert_eq!((gear.name, gear.lit, gear.sunk), (GEAR_NAME, false, true));
    assert_eq!(gear.press, HeaderIntent::ToggleSettings);
    let on: Vec<BandKey> = band_keys(false, Some(true)).collect();
    assert!(on[0].lit && on[0].glyph != lamp.glyph);
    assert_eq!(on[0].press, HeaderIntent::SetLights(false));
    assert_eq!(
        on[0].prims([0.0, 0.0, 20.0, 20.0], false, false, 1.0).len(),
        3
    );
    // A one-ground theme has no lamp.
    assert_eq!(
        band_keys(false, None).collect::<Vec<_>>(),
        [BandKey {
            sunk: false,
            ..gear
        }]
    );
}

#[test]
fn a_lit_bare_key_wears_the_lamps_yellow_and_a_glow() {
    let yellow = |alpha| Ink::Rgba(rgba_unmultiplied(0xff, 0xc8, 0x3d, alpha));
    let prims = bare_key([100.0, 4.0, 124.0, 26.0], "B", false, false, true, 1.0);
    assert_eq!(
        prims[..2],
        [
            ScenePrim::Circle([112.0, 15.0], 10.0, yellow(20)),
            ScenePrim::Circle([112.0, 15.0], 8.5, yellow(51)),
        ]
    );
    assert_golden(&prims[2..], &["text \"B\" 112,15 Centre Body@14 #ffc83dff"]);
    let unlit = bare_key([100.0, 4.0, 124.0, 26.0], "B", false, false, false, 1.0);
    assert_golden(&unlit, &["text \"B\" 112,15 Centre Body@14 FlowGearInk*1"]);
}

#[test]
fn the_size_value_and_layer_hover_pin_shapes() {
    assert_golden(
        &sample_value([10.0, 2.0, 30.0, 22.0], 24.0, "1.5x", &FixedMeasure),
        &[
            "rect 7,28 33,43 r2 Chrome*1",
            "text \"1.5x\" 9,30 TopLeft Monospace@11 TextPrimary*1",
        ],
    );
    assert_golden(
        &[layer_hover([10.0, 2.0, 34.0, 26.0])],
        &["rect 12,4 32,24 r4 BareHover*1"],
    );
}

#[test]
fn side_segment_emits_lit_glow_dot_and_word() {
    let flow = FlowHeaderState::of(
        &LiveLaneStyle::default(),
        Some(1.0),
        Some(1.0),
        None,
        Default::default(),
    );
    let segment = SideSegment::of(LaneSide::Trail, &flow);
    let prims = side_segment(
        [10.0, 4.0, 70.0, 26.0],
        segment,
        true,
        false,
        false,
        Token::Warn.into(),
    );
    assert_golden(
        &prims,
        &[
            "circle 16.5,15 r5.5 FlowKeyLitDot*0.08",
            "circle 16.5,15 r4 FlowKeyLitDot*0.2",
            "circle 16.5,15 r2.5 FlowKeyLitDot*1",
            "text \"Trail\" 24,15 Left Body@11.5 FlowKeyUpInk*1",
        ],
    );
}
