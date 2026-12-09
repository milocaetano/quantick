//! Headless golden tests for the market palette row scene builder.

use quantick_appearance::scene::{Align, Ink, ScenePrim, TextMeasure};
use quantick_appearance::{FontRole, Token};
use quantick_workspace::market_list::{MarketRow, MarketStatus, VenueKind};

use super::row_scene;

struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn measure(&self, text: &str, _font: FontRole, size: f32) -> [f32; 2] {
        [text.len() as f32 * size * 0.5, size]
    }
}

fn sample_row(kind: VenueKind) -> MarketRow {
    MarketRow {
        feed_id: "binance".to_owned(),
        venue: "Binance".to_owned(),
        chip: 'B',
        kind,
        symbol: "BTCUSDT".to_owned(),
        asset: "BTC".to_owned(),
        user_added: false,
        bar: None,
        context_bars: Vec::new(),
        status: MarketStatus::Live,
        price: Some("64250.5".to_owned()),
        price_dim: false,
        trades_per_s: Some(12),
        tabs: Vec::new(),
        hover: None,
    }
}

#[test]
fn selected_row_emits_highlight_chip_symbol_venue_and_right_cells() {
    let row = sample_row(VenueKind::Live);
    let prims = row_scene([0.0, 0.0, 600.0, 36.0], &row, true, &FixedMeasure);
    assert!(matches!(
        prims[0],
        ScenePrim::Rect([0.0, 0.0, 600.0, 36.0], 6.0, Ink::Token(Token::Control, 1.0))
    ));
    assert!(matches!(
        prims[1],
        ScenePrim::OutlinedRect([10.0, 8.0, 30.0, 28.0], 5.0, _, _)
    ));
    let texts: Vec<_> = prims
        .iter()
        .filter_map(|p| match p {
            ScenePrim::Text(run) => Some((run.text.as_str(), run.align, run.at[0])),
            _ => None,
        })
        .collect();
    assert_eq!(texts[0], ("B", Align::Centre, 20.0));
    assert_eq!(texts[1], ("BTCUSDT", Align::Left, 40.0));
    assert_eq!(texts[2].0, "Binance");
    assert!(texts[2].2 >= 116.0);
    // Right-aligned columns step left without overlapping.
    assert_eq!(texts[3].0, "64250.5");
    assert_eq!(texts[3].1, Align::Right);
    assert!(texts[4].2 < texts[3].2);
    assert!(texts[5].2 < texts[4].2);
}

#[test]
fn unselected_replay_row_skips_highlight_and_uses_replay_chip_ink() {
    let row = sample_row(VenueKind::Replay);
    let prims = row_scene([0.0, 0.0, 600.0, 36.0], &row, false, &FixedMeasure);
    assert!(matches!(prims[0], ScenePrim::OutlinedRect(..)));
    let ScenePrim::Text(chip) = &prims[1] else {
        panic!("expected chip text");
    };
    assert_eq!(chip.ink, Ink::Token(Token::ReplayInk, 1.0));
}
