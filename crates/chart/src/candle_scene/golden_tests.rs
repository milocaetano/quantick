//! Golden tests for candle depth-clear, lit-flow casing plates, and candle
//! aggression summary dots.

use quantick_appearance::color::{PremultipliedRgba, RgbaExt as _};
use quantick_appearance::scene::ScenePrim;
use quantick_appearance::{ResolvedTheme, Token};
use quantick_orderflow::projection::CandleDot;
use rust_decimal::Decimal;

use super::{candle_aggression_prims, casing_prims, clear_bar_prim};
use crate::candle_casing::LaidCandle;
use crate::geometry::{CandleGeometry, PixelRect, PriceScale, VerticalSegment};
use crate::style::ResolvedCandlePaint;
use quantick_appearance::scene::testkit::assert_golden;

#[test]
fn clear_bar_prim_covers_high_low_band() {
    let bg = PremultipliedRgba::from_rgb(0x11, 0x22, 0x33);
    let prim = clear_bar_prim(100.0, 4.0, (20.0, 80.0), bg);
    assert_golden(&[prim], &["rect 96,20 104,80 r0 #112233ff"]);
}

#[test]
fn casing_prims_emit_body_and_wick_plates_in_casing_token() {
    let geometry = CandleGeometry {
        body: PixelRect {
            left: 10.0,
            right: 16.0,
            top: 40.0,
            bottom: 60.0,
        },
        upper_wick: Some(VerticalSegment {
            x: 13.0,
            top: 20.0,
            bottom: 40.0,
        }),
        lower_wick: None,
    };
    let paint = ResolvedCandlePaint {
        fill: Some([0, 200, 0, 255]),
        outline: [0; 4],
        wick: Some([0, 200, 0, 255]),
        outline_width: 1.0,
        wick_width: 1.0,
        corner_radius: 0.0,
        min_body_height: 1.0,
    };
    let mut prims = Vec::new();
    casing_prims(
        &mut prims,
        &LaidCandle::Geometry(geometry),
        13.0,
        &paint,
        (1.0, 1.5),
    );
    assert_golden(
        &prims,
        &[
            "rect 8.5,38.5 17.5,61.5 r0 Casing*1",
            "rect 11,18.5 15,61.5 r0 Casing*1",
        ],
    );
}

#[test]
fn candle_aggression_emits_circles_then_shared_pie_mesh() {
    let theme = ResolvedTheme::bundled_dark();
    let scale = PriceScale::from_range(100.0, 200.0, 0.0, 100.0);
    let marks = [
        CandleDot {
            slot: 0,
            last_slot: 0,
            price: Decimal::from(150),
            buy_quantity: Decimal::from(10),
            sell_quantity: Decimal::ZERO,
            trade_count: 1,
            radius_px: 4.0,
        },
        CandleDot {
            slot: 1,
            last_slot: 3,
            price: Decimal::from(125),
            buy_quantity: Decimal::ZERO,
            sell_quantity: Decimal::from(10),
            trade_count: 2,
            radius_px: 5.0,
        },
        CandleDot {
            slot: 4,
            last_slot: 4,
            price: Decimal::from(175),
            buy_quantity: Decimal::from(3),
            sell_quantity: Decimal::from(7),
            trade_count: 4,
            radius_px: 6.0,
        },
    ];
    let opacity = 0.7;
    let prims =
        candle_aggression_prims(&marks, &scale, |slot| (slot as f32) * 10.0, theme, opacity);
    assert_eq!(prims.len(), 3, "two single-sided circles then one pie mesh");

    let buy = theme.color(Token::Buy).gamma_multiply(opacity);
    let sell = theme.color(Token::Sell).gamma_multiply(opacity);
    let hex = |c: PremultipliedRgba| {
        let [r, g, b, a] = c.to_array();
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    };
    assert_golden(
        &prims[..2],
        &[
            &format!("circle 0,50 r4 {}", hex(buy)),
            &format!("circle 20,75 r5 {}", hex(sell)),
        ],
    );
    match &prims[2] {
        ScenePrim::Mesh(mesh) => {
            assert!(!mesh.vertices.is_empty());
            assert_eq!(mesh.indices.len() % 3, 0);
            assert!(mesh.vertices.iter().any(|(_, c)| *c == buy));
            assert!(mesh.vertices.iter().any(|(_, c)| *c == sell));
        }
        other => panic!("expected shared pie mesh, got {other:?}"),
    }
}
