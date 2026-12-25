//! Paint list for one row of the "Open a market" palette.
//!
//! Layout and text placement are decided headlessly using [`TextMeasure`], so
//! the symbol, venue and right-aligned status columns never overlap.

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_workspace::market_list::{MarketRow, StatusTone, VenueKind};

const CHIP_SIZE_PX: f32 = 20.0;

fn status_token(tone: StatusTone) -> Token {
    match tone {
        StatusTone::Muted => Token::TextMuted,
        StatusTone::Open => Token::Buy,
        StatusTone::Warn => Token::Amber,
        StatusTone::Replay => Token::ReplayInk,
        StatusTone::Add => Token::Accent,
    }
}

/// Paint list for one market palette row inside `bounds` (`[left, top, right, bottom]`).
#[must_use]
pub fn row_scene(
    bounds: [f32; 4],
    row: &MarketRow,
    selected: bool,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let [left, top, right, bottom] = bounds;
    let y = (top + bottom) * 0.5;
    let fade = if row.selectable() { 1.0 } else { 0.5 };
    let mut prims = Vec::with_capacity(8);

    if selected {
        prims.push(ScenePrim::Rect(bounds, 6.0, Token::Control.into()));
    }

    let chip_cx = left + 20.0;
    let half = CHIP_SIZE_PX * 0.5;
    let chip = [chip_cx - half, y - half, chip_cx + half, y + half];
    prims.push(ScenePrim::Plate(
        chip,
        [5.0; 4],
        Token::Inset.into(),
        Some(Stroke {
            width: 1.0,
            ink: Token::Border.into(),
        }),
    ));

    let chip_token = if row.kind == VenueKind::Replay {
        Token::ReplayInk
    } else {
        Token::TextMuted
    };
    prims.push(ScenePrim::Text(TextRun {
        at: [chip_cx, y],
        text: row.chip.to_string(),
        ink: Ink::Token(chip_token, fade),
        align: Align::Centre,
        font: FontRole::Body,
        size: 10.0,
    }));

    let symbol_x = chip[2] + 10.0;
    let [symbol_w, _] = measure.measure(&row.symbol, FontRole::Body, 13.0);
    prims.push(ScenePrim::Text(TextRun {
        at: [symbol_x, y],
        text: row.symbol.clone(),
        ink: Ink::Token(Token::TextPrimary, fade),
        align: Align::Left,
        font: FontRole::Body,
        size: 13.0,
    }));

    let venue_x = (chip[2] + 86.0).max(symbol_x + symbol_w + 10.0);
    prims.push(ScenePrim::Text(TextRun {
        at: [venue_x, y],
        text: row.venue.clone(),
        ink: Ink::Token(Token::TextMuted, fade),
        align: Align::Left,
        font: FontRole::Body,
        size: 12.5,
    }));

    let price_token = if row.price_dim {
        Token::TextFaint
    } else {
        Token::TextPrimary
    };
    let cells = [
        (row.price.clone(), FontRole::Monospace, 12.0, price_token),
        (
            row.rate_label(),
            FontRole::Monospace,
            11.5,
            Token::TextFaint,
        ),
        (
            Some(row.status.label()),
            FontRole::Body,
            11.0,
            status_token(row.status.tone()),
        ),
    ];
    let mut x = right - 10.0;
    for (text, font, size, token) in cells
        .into_iter()
        .filter_map(|(t, f, s, k)| Some((t?, f, s, k)))
    {
        let [w, _] = measure.measure(&text, font, size);
        prims.push(ScenePrim::Text(TextRun {
            at: [x, y],
            text,
            ink: Ink::Token(token, fade),
            align: Align::Right,
            font,
            size,
        }));
        x = x - w - 16.0;
    }

    prims
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
