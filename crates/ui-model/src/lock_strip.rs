//! The strip at the top of a chart that says what a lock script said of its last
//! orders: its words, how much they matter, its place and how it looks. The app
//! paints it on the chart, so it takes no click and no key.
//!
//! It stands over the chart and never over a control: BUY and SELL are in the
//! toolbar above the chart, and the position card with its Close and Reverse, the
//! banner of the trading lock's files, an agent's popup and the legend of the
//! chart's indicators keep their place.

use quantick_appearance::scene::{Align, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, ResolvedTheme, Token};
use quantick_chart::geometry::PixelRect;
use quantick_engine::civil::{ClockPrecision, TzOffset, fmt_clock};
use quantick_paper::plugin_api::notices::Level;
use quantick_paper::plugin_api::top_bar::Tone;
use quantick_session::lock_notices::LockNotices;

use crate::lamps;

/// The position card's area in the window.
pub const CARD_AREA: &str = "paper_position_hud";
/// The unreadable-rules banner's area in the window.
pub const BANNER_AREA: &str = "lock-unreadable";

/// Between the strip and whatever is beside or above it.
const GAP: f32 = 8.0;
/// The widest it gets.
const MAX_WIDTH: f32 = 560.0;
/// Kept free at the pane's left for the position card, whether one is up or not,
/// so that the strip stays where it is when a fill opens it.
const CARD_ROOM: f32 = 320.0;
/// Narrower than this beside that room, it goes under the card.
const LEAST_BESIDE: f32 = 320.0;
/// The most lines of a long sentence, fewer in a chart too low for them; the
/// last one ends in an ellipsis.
const MAX_LINES: usize = 4;
/// The coloured edge at its left.
const RAIL: f32 = 4.0;
/// Between its edge and its words.
const PAD: [f32; 2] = [12.0, 7.0];
const FROM_PX: f32 = 10.5;
const TEXT_PX: f32 = 13.0;

/// What the strip says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockStrip {
    /// Who says it and when: `LOCK SCRIPT 14:03:22`, and `×3` said three times.
    pub from: String,
    pub text: String,
    pub level: Level,
}

impl LockStrip {
    /// What `notices` calls for now, times in `tz`; `None` paints nothing.
    #[must_use]
    pub fn read(notices: &LockNotices, tz: TzOffset) -> Option<Self> {
        let said = notices.message()?;
        let from = said.message.from.to_uppercase();
        let time = fmt_clock(said.at_ms, tz, ClockPrecision::Second);
        let times = if said.times > 1 {
            format!("  ×{}", said.times)
        } else {
            String::new()
        };
        Some(Self {
            from: format!("{from}  {time}{times}"),
            text: said.message.text.clone(),
            level: said.message.level,
        })
    }
}

/// What the strip keeps clear of, in the window.
#[derive(Debug, Clone, Default)]
pub struct Around {
    /// The chart that owns order entry.
    pub pane: Option<PixelRect>,
    /// The position card, while it is up.
    pub card: Option<PixelRect>,
    /// What hangs over the window's top, and the legend of the chart's indicators.
    pub above: Vec<PixelRect>,
}

impl LockStrip {
    /// The strip laid out in the window; nothing without a pane.
    #[must_use]
    pub fn scene(
        &self,
        around: &Around,
        theme: &ResolvedTheme,
        measure: &dyn TextMeasure,
    ) -> Vec<ScenePrim> {
        let Some(pane) = around.pane else {
            return Vec::new();
        };
        let [left, top, width] = place(pane, around.card, &around.above);
        let room = (width - RAIL - 2.0 * PAD[0]).max(0.0);
        let size = |font, points: f32| points / theme.typography.scale(font);
        let (small, body) = (
            size(FontRole::Small, FROM_PX),
            size(FontRole::Body, TEXT_PX),
        );
        let mut rows = vec![(
            self.from.clone(),
            Token::TextSupport,
            FontRole::Small,
            small,
        )];
        let wide = |text: &str| measure.measure(text, FontRole::Body, body)[0];
        let tall = |text: &str, font, size| measure.measure(text, font, size)[1];
        let free =
            pane.bottom - GAP - top - 2.0 * PAD[1] - tall(&self.from, FontRole::Small, small);
        let fits = |lines: &usize| tall("Ag", FontRole::Body, body) * *lines as f32 <= free;
        let most = (2..=MAX_LINES).take_while(fits).last().unwrap_or(1);
        rows.extend(
            (wrapped(&self.text, room, most, wide).into_iter())
                .map(|line| (line, Token::TextPrimary, FontRole::Body, body)),
        );
        let mut y = top + PAD[1];
        let words = rows.into_iter().map(|(text, ink, font, size)| {
            let height = measure.measure(&text, font, size)[1];
            let run = TextRun {
                at: [left + RAIL + PAD[0], y],
                text,
                ink: ink.into(),
                align: Align::TopLeft,
                font,
                size,
            };
            y += height;
            ScenePrim::FittedText(run, room)
        });
        let words: Vec<_> = words.collect();
        let bottom = y + PAD[1];
        let rail = match self.level {
            Level::Info => Token::Border.into(),
            Level::Warn => Token::Warn.into(),
            Level::Block => {
                let [r, g, b] = lamps::rgb(Tone::Stop, theme.dark).unwrap_or_default();
                PremultipliedRgba::from_rgb(r, g, b).into()
            }
        };
        let edge = Stroke {
            width: 1.0,
            ink: rail,
        };
        let card = [left, top, left + width, bottom];
        let mut prims = vec![
            ScenePrim::Plate(card, [4.0; 4], Token::TagBg.into(), Some(edge)),
            ScenePrim::Rect([left, top, left + RAIL, bottom], 2.0, rail),
        ];
        prims.extend(words);
        prims
    }
}

/// `text` broken between words into lines of at most `room`, the rest of it on
/// the last of `most`.
fn wrapped(text: &str, room: f32, most: usize, wide: impl Fn(&str) -> f32) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let full = lines.len() == most;
        let Some(line) = lines.last_mut() else { break };
        let longer = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if line.is_empty() || full || wide(&longer) <= room {
            *line = longer;
        } else {
            lines.push(word.to_owned());
        }
    }
    lines
}

/// Where the strip's left, top and width go in `pane`, the one that owns order
/// entry: beside the position `card`'s room, or under the card in a narrow pane;
/// always below those of `above` it would touch.
#[must_use]
fn place(pane: PixelRect, card: Option<PixelRect>, above: &[PixelRect]) -> [f32; 3] {
    let room = pane.width() - CARD_ROOM - 2.0 * GAP;
    let covered = card.is_some_and(|card| card.right > pane.left + CARD_ROOM);
    let ([left, width], mut top) = if room >= LEAST_BESIDE && !covered {
        let width = room.min(MAX_WIDTH);
        let centred = f32::midpoint(pane.left, pane.right) - width / 2.0;
        let left = centred.max(pane.left + CARD_ROOM + GAP);
        ([left, width], pane.top + GAP)
    } else {
        let width = (pane.width() - 2.0 * GAP).clamp(0.0, MAX_WIDTH);
        let top = card.map_or(pane.top, |card| card.bottom.max(pane.top)) + GAP;
        ([pane.left + GAP, width], top)
    };
    for over in above {
        if over.left < left + width && over.right > left {
            top = top.max(over.bottom + GAP);
        }
    }
    [left, top, width]
}

#[cfg(test)]
#[path = "lock_strip_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "lock_strip_independent_tests.rs"]
mod independent_tests;
