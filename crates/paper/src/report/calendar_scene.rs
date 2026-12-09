//! Paint lists for the paper-trading month calendar: weekday headers and day
//! cells. The window allocates each cell, senses clicks and hover, and blits
//! the primitives built here.

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextRun};
use quantick_appearance::{
    FontRole, PremultipliedRgba, ResolvedTheme, Token, color::with_opacity, paper,
};
use rust_decimal::Decimal;

use super::calendar::{DayFace, DayStat};

/// How strongly a day with trades is washed with its outcome colour.
pub const DAY_TINT_ALPHA: u8 = 46;
/// How strongly a non-solid picked day is washed with the accent colour (22%).
const ACTIVE_TINT_ALPHA: u8 = 56;
/// Where the day number sits inside its cell.
const DAY_NUMBER_BASELINE_PX: f32 = 11.0;
/// Where the day's figure sits, measured up from the cell's bottom.
const DAY_COUNT_BASELINE_PX: f32 = 7.0;
/// Corner radius of a day cell body.
const CELL_RADIUS_PX: f32 = 3.0;

/// A day's wash: the ledger's own signed ink for its net (`paper::pnl_ink`).
#[must_use]
pub fn day_tint(theme: &ResolvedTheme, net: Decimal) -> PremultipliedRgba {
    let token = paper::pnl_ink(theme, Token::Inset, net.cmp(&Decimal::ZERO));
    with_opacity(theme.color(token), DAY_TINT_ALPHA)
}

/// Inputs for one calendar day cell.
#[derive(Debug, Clone, Copy)]
pub struct DayCellInput {
    pub bounds: [f32; 4],
    pub day: i64,
    pub in_month: bool,
    pub picked: bool,
    pub hovered: bool,
    pub face: DayFace,
    pub stat: Option<DayStat>,
}

/// Paint list for one calendar day cell. `figure` is returned separately with
/// its clip rectangle (`body`) so wide figures never print into a neighbour.
#[derive(Debug, Clone, PartialEq)]
pub struct DayCellScene {
    pub body: [f32; 4],
    pub prims: Vec<ScenePrim>,
    pub figure: Option<ScenePrim>,
}

/// One weekday column header centred in `bounds`.
#[must_use]
pub fn weekday_header_scene(bounds: [f32; 4], label: &str) -> Vec<ScenePrim> {
    let [left, top, right, bottom] = bounds;
    vec![ScenePrim::Text(TextRun {
        at: [(left + right) * 0.5, (top + bottom) * 0.5],
        text: label.to_owned(),
        ink: Token::TextFaint.into(),
        align: Align::Centre,
        font: FontRole::Monospace,
        size: 9.0,
    })]
}

/// Paint list for one calendar day cell in `theme`.
#[must_use]
pub fn day_cell_scene(input: DayCellInput, theme: &ResolvedTheme) -> DayCellScene {
    let [left, top, right, bottom] = input.bounds;
    let body = [left + 1.0, top + 1.0, right - 1.0, bottom - 1.0];
    let solid = input.picked && input.face.fills_pick();
    let accent = theme.color(Token::Accent);
    let (fill, edge) = if solid {
        (Some(Ink::Rgba(accent)), Some(Ink::Rgba(accent)))
    } else if input.picked {
        (
            Some(Ink::Rgba(with_opacity(accent, ACTIVE_TINT_ALPHA))),
            Some(Ink::Rgba(accent)),
        )
    } else if let Some(stat) = input.stat {
        (
            Some(Ink::Rgba(day_tint(theme, stat.net))),
            Some(Token::Border.into()),
        )
    } else {
        (input.hovered.then(|| Token::Control.into()), None)
    };

    let mut prims = Vec::with_capacity(3);
    if let Some(fill) = fill {
        prims.push(ScenePrim::Rect(body, CELL_RADIUS_PX, fill));
    }
    if let Some(edge) = edge {
        prims.push(ScenePrim::RectStroke(
            body,
            CELL_RADIUS_PX,
            Stroke {
                width: 1.0,
                ink: edge,
            },
        ));
    }

    let ink = if solid {
        Ink::Rgba(theme.ink_on(accent))
    } else if input.picked || (input.in_month && input.stat.is_some()) {
        Token::TextPrimary.into()
    } else if input.in_month {
        Token::TextMuted.into()
    } else {
        Token::TextFaint.into()
    };

    let scale = theme.typography.layout_scale();
    let center_x = (body[0] + body[2]) * 0.5;
    prims.push(ScenePrim::Text(TextRun {
        at: [center_x, body[1] + DAY_NUMBER_BASELINE_PX * scale],
        text: format!("{}", input.day),
        ink,
        align: Align::Centre,
        font: FontRole::Monospace,
        size: 11.0,
    }));

    let figure = input.stat.map(|stat| {
        let color = match input.face {
            _ if solid => ink,
            DayFace::Trades => Token::TextFaint.into(),
            DayFace::Net => {
                paper::pnl_ink(theme, Token::Inset, stat.net.cmp(&Decimal::ZERO)).into()
            }
        };
        ScenePrim::Text(TextRun {
            at: [center_x, body[3] - DAY_COUNT_BASELINE_PX * scale],
            text: input.face.figure(&stat),
            ink: color,
            align: Align::Centre,
            font: FontRole::Monospace,
            size: 8.0,
        })
    });

    DayCellScene {
        body,
        prims,
        figure,
    }
}

#[cfg(test)]
#[path = "calendar_scene_tests.rs"]
mod tests;
