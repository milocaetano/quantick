//! Headless golden tests for the strategy-describe preview plot scene builder.

use quantick_appearance::Token;
use quantick_appearance::scene::{Ink, ScenePrim};
use quantick_engine::{Bar, Side};
use quantick_session::strategies::LiveClose;
use rust_decimal::Decimal;

use super::plot_scene;
use crate::strategy_describe::{HistoricalClose, Marker};

fn close_at(slot: usize, price: i64) -> HistoricalClose {
    let px = Decimal::from(price);
    HistoricalClose {
        close: LiveClose {
            slot,
            poc: None,
            bar: Bar {
                open_time: slot as i64 * 1000,
                close_time: slot as i64 * 1000 + 999,
                open: px,
                high: px,
                low: px,
                close: px,
                buy_volume: Decimal::ONE,
                sell_volume: Decimal::ZERO,
                trade_count: 1,
            },
        },
        region: None,
    }
}

#[test]
fn empty_history_emits_no_prims() {
    let prims = plot_scene(
        [0.0, 0.0, 200.0, 96.0],
        &[],
        &[],
        Token::Inset.into(),
        Token::TextPrimary.into(),
    );
    assert!(prims.is_empty());
}

#[test]
fn plot_scene_emits_background_polyline_and_buy_sell_triangles() {
    let history = vec![close_at(10, 100), close_at(15, 110), close_at(20, 105)];
    let markers = vec![
        Marker {
            slot: 10,
            close_time: 10_999,
            side: Side::Buy,
        },
        Marker {
            slot: 20,
            close_time: 20_999,
            side: Side::Sell,
        },
    ];
    let prims = plot_scene(
        [0.0, 0.0, 214.0, 96.0],
        &history,
        &markers,
        Token::Inset.into(),
        Token::TextPrimary.into(),
    );
    assert_eq!(prims.len(), 4);
    assert!(matches!(
        prims[0],
        ScenePrim::Rect([0.0, 0.0, 214.0, 96.0], 3.0, _)
    ));
    assert!(matches!(&prims[1], ScenePrim::Line(pts, _) if pts.len() == 3));
    assert!(matches!(
        &prims[2],
        ScenePrim::Polygon(tri, Ink::Token(Token::Buy, _)) if tri.len() == 3 && tri[1][1] > tri[0][1]
    ));
    assert!(matches!(
        &prims[3],
        ScenePrim::Polygon(tri, Ink::Token(Token::Sell, _)) if tri.len() == 3 && tri[1][1] < tri[0][1]
    ));
}
