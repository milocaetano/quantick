use super::*;
use crate::{BubbleStyle, HeatmapConfig};

/// The slider and `orderflow.bubbles.size.set` both set through
/// `try_set`: a refused gain changes nothing, an admitted one moves only
/// its own target.
#[test]
fn try_set_admits_only_finite_in_range_gains_and_moves_one_target() {
    for refused in [
        f64::NAN,
        f64::INFINITY,
        0.0,
        -1.0,
        0.249_999_999_9,
        3.000_000_1,
    ] {
        assert_eq!(admitted_bubble_display_scale(refused), None, "{refused}");
    }
    for admitted in [0.25, 1.0, 3.0] {
        assert_eq!(
            admitted_bubble_display_scale(admitted),
            Some(admitted as f32)
        );
    }
    let mut scale = BubbleDisplayScale::default();
    for target in [BubbleScaleTarget::Tape, BubbleScaleTarget::Candle] {
        for refused in [f32::NAN, f32::INFINITY, 0.0, 4.0] {
            assert!(!scale.try_set(target, refused));
            assert_eq!(scale, BubbleDisplayScale::default());
        }
    }
    assert!(scale.try_set(BubbleScaleTarget::Tape, 2.0));
    assert!(scale.try_set(BubbleScaleTarget::Candle, 0.5));
    assert_eq!(
        scale,
        BubbleDisplayScale {
            tape: 2.0,
            candle: 0.5
        }
    );
}

#[test]
fn omitted_identity_preserves_legacy_presets_and_partial_pairs_default() {
    let mut style = BubbleStyle::default();
    let old = toml::to_string(&style).unwrap();
    assert!(!old.contains("display_scale"));
    assert_eq!(toml::from_str::<BubbleStyle>(&old).unwrap(), style);
    assert_eq!(
        toml::from_str::<BubbleDisplayScale>("tape = 0.5").unwrap(),
        BubbleDisplayScale {
            tape: 0.5,
            candle: 1.0
        }
    );
    style.display_scale.set(BubbleScaleTarget::Candle, 2.0);
    assert_eq!(
        toml::from_str::<BubbleStyle>(&toml::to_string(&style).unwrap()).unwrap(),
        style
    );
}

#[test]
fn gains_are_bounded_independent_and_do_not_invalidate_factual_tape() {
    let base = HeatmapConfig::default();
    let mut changed = base.clone();
    changed.bubbles.display_scale = BubbleDisplayScale {
        tape: 0.0,
        candle: 99.0,
    };
    changed.bubbles.sanitize();
    assert_eq!(
        changed.bubbles.display_scale,
        BubbleDisplayScale {
            tape: 0.25,
            candle: 3.0
        }
    );
    assert!(base.same_tape_settings(&changed));
    assert!(base.same_tape_grouping(&changed));
    assert_eq!(base.volume_dots.tick_bubbles, None);
    assert_eq!(changed.volume_dots.tick_bubbles, None);
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(sane_bubble_display_scale(value), 1.0);
    }
    changed
        .bubbles
        .display_scale
        .set(BubbleScaleTarget::Tape, 0.5);
    assert_eq!(changed.bubbles.display_scale.candle, 3.0);
}

#[test]
fn the_candle_gain_paints_only_on_a_tick_chart() {
    let set = BubbleDisplayScale {
        tape: 2.0,
        candle: 0.5,
    };
    assert_eq!(set.painted(true), set);
    assert_eq!(
        set.painted(false),
        BubbleDisplayScale {
            tape: 2.0,
            candle: 1.0
        }
    );
}
