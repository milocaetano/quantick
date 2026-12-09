//! Headless golden tests for the calendar scene builder.

use quantick_appearance::scene::{Ink, ScenePrim};
use quantick_appearance::{Appearance, LIGHT, ResolvedTheme, Token, color::with_opacity, paper};
use rust_decimal::Decimal;

use super::*;

#[test]
fn a_day_is_tinted_with_the_ledger_s_ink() {
    let dark = ResolvedTheme::default();
    let wash = |color| with_opacity(color, DAY_TINT_ALPHA);
    assert_eq!(day_tint(&dark, Decimal::ONE), wash(dark.color(Token::Buy)));
    assert_eq!(
        day_tint(&dark, -Decimal::ONE),
        wash(dark.color(Token::Sell))
    );
    assert_eq!(
        day_tint(&dark, Decimal::ZERO),
        wash(dark.color(Token::TextMuted))
    );

    let mut appearance = Appearance::default();
    appearance.apply(LIGHT).unwrap();
    let light = appearance.resolved();
    for value in [Decimal::ONE, -Decimal::ONE, Decimal::ZERO] {
        let token = paper::pnl_ink(light, Token::Inset, value.cmp(&Decimal::ZERO));
        assert_eq!(day_tint(light, value), wash(light.color(token)), "{value}");
    }
    assert_ne!(day_tint(light, Decimal::ONE), wash(light.color(Token::Buy)));
    assert_ne!(
        day_tint(light, -Decimal::ONE),
        wash(light.color(Token::Sell))
    );
}

#[test]
fn weekday_header_centres_label_in_faint_mono() {
    let prims = weekday_header_scene([0.0, 0.0, 40.0, 20.0], "Mo");
    assert_eq!(prims.len(), 1);
    let ScenePrim::Text(run) = &prims[0] else {
        panic!("expected text prim");
    };
    assert_eq!(run.at, [20.0, 10.0]);
    assert_eq!(run.text, "Mo");
    assert_eq!(run.ink, Ink::Token(Token::TextFaint, 1.0));
}

#[test]
fn picked_net_day_cell_fills_solid_and_emits_clipped_figure() {
    let dark = ResolvedTheme::default();
    let scene = day_cell_scene(
        DayCellInput {
            bounds: [10.0, 20.0, 50.0, 50.0],
            day: 14,
            in_month: true,
            picked: true,
            hovered: false,
            face: DayFace::Net,
            stat: Some(DayStat {
                trades: 3,
                wins: 2,
                net: Decimal::new(125, 1),
            }),
        },
        &dark,
    );
    assert_eq!(scene.body, [11.0, 21.0, 49.0, 49.0]);
    assert_eq!(scene.prims.len(), 3);
    assert!(matches!(scene.prims[0], ScenePrim::Rect(_, 3.0, _)));
    assert!(matches!(scene.prims[1], ScenePrim::RectStroke(_, 3.0, _)));
    assert!(matches!(&scene.prims[2], ScenePrim::Text(r) if r.text == "14"));
    assert!(matches!(scene.figure, Some(ScenePrim::Text(ref r)) if r.text == "+12.5"));
}

#[test]
fn empty_unhovered_day_emits_only_day_number() {
    let dark = ResolvedTheme::default();
    let scene = day_cell_scene(
        DayCellInput {
            bounds: [0.0, 0.0, 32.0, 28.0],
            day: 3,
            in_month: false,
            picked: false,
            hovered: false,
            face: DayFace::Trades,
            stat: None,
        },
        &dark,
    );
    assert_eq!(scene.prims.len(), 1);
    assert!(scene.figure.is_none());
    let ScenePrim::Text(run) = &scene.prims[0] else {
        panic!("expected day number text");
    };
    assert_eq!(run.text, "3");
    assert_eq!(run.ink, Ink::Token(Token::TextFaint, 1.0));
}
