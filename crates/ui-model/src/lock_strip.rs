//! The strip at the top of a chart that says what a lock script said of its last
//! orders, and asks its question: its words, how much they matter, its place and
//! how it looks. The app paints a message on the chart, so it takes no click; a
//! question's two buttons take one, each past the [`press_guard`]. Neither takes a
//! key.
//!
//! It stands over the chart and never over a control: BUY and SELL are in the
//! toolbar above the chart, and the position card with its Close and Reverse, the
//! banner of the trading lock's files, an agent's popup and the legend of the
//! chart's indicators keep their place.

use quantick_appearance::scene::{Align, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, ResolvedTheme, Token};
use quantick_chart::geometry::PixelRect;
use quantick_engine::civil::{ClockPrecision, TzOffset, fmt_clock};
use quantick_paper::account::SCRIPT_LOCK;
use quantick_paper::plugin_api::notices::Level;
use quantick_paper::plugin_api::top_bar::Tone;
use quantick_session::lock_notices::LockNotices;

use crate::lamps;

pub mod press_guard;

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
/// A button's height, its least width, and the air at each side of its word.
const BUTTON: [f32; 3] = [26.0, 88.0, 14.0];

/// What the strip says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockStrip {
    /// Who says it and when: `LOCK SCRIPT 14:03:22`, and `×3` said three times.
    pub from: String,
    /// Empty once the message left and its question stands.
    pub text: String,
    pub level: Level,
    pub asks: Option<Asks>,
}

/// The question of the strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asks {
    pub id: String,
    /// The script that asks and the id: what tells one question from another.
    pub key: String,
    pub text: String,
    /// Yes, then no: what the buttons say.
    pub buttons: [String; 2],
    /// The seconds left, and what a yes does.
    pub note: String,
}

/// The strip laid out: what to paint, the box it fills, and its buttons, yes then
/// no.
#[derive(Debug, Clone, PartialEq)]
pub struct Laid {
    pub prims: Vec<ScenePrim>,
    pub card: [f32; 4],
    pub buttons: Option<[[f32; 4]; 2]>,
}

impl Laid {
    /// Whether the `pointer` is on a button as they are laid out now, not as they
    /// were painted before.
    #[must_use]
    pub fn is_over(&self, pointer: Option<[f32; 2]>) -> bool {
        (self.buttons.iter().flatten()).any(|button| holds(*button, pointer))
    }
}

impl LockStrip {
    /// What `notices` calls for now, times in `tz`, on a chart whose orders go to a
    /// `broker` or not; `None` paints nothing.
    #[must_use]
    pub fn read(notices: &LockNotices, tz: TzOffset, broker: bool) -> Option<Self> {
        let asks = notices.question().map(|(asks, seconds)| Asks {
            id: asks.id.clone(),
            key: format!("{}: {}", asks.by, asks.id),
            text: asks.text.clone(),
            buttons: [
                // A broker's orders are not what it pauses.
                if broker {
                    format!("{} (simulator only)", asks.yes)
                } else {
                    asks.yes.clone()
                },
                asks.no.clone(),
            ],
            note: {
                // Ahead of what a small chart cuts off.
                let only = if broker { "Simulator only · " } else { "" };
                format!("{only}{seconds} s · {}: {}", asks.yes, asks.on_yes)
            },
        });
        let Some(said) = notices.message() else {
            return asks.map(|asks| Self {
                from: SCRIPT_LOCK.name.to_uppercase(),
                text: String::new(),
                level: Level::Info,
                asks: Some(asks),
            });
        };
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
            asks,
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
    pub pointer: Option<[f32; 2]>,
}

impl LockStrip {
    /// The strip laid out in the window; `None` without a pane.
    #[must_use]
    pub fn scene(
        &self,
        around: &Around,
        theme: &ResolvedTheme,
        measure: &dyn TextMeasure,
    ) -> Option<Laid> {
        let pane = around.pane?;
        let [left, top, width] = place(pane, around.card, &around.above);
        let room = (width - RAIL - 2.0 * PAD[0]).max(0.0);
        let size = |font, points: f32| points / theme.typography.scale(font);
        let (small, body) = (
            size(FontRole::Small, FROM_PX),
            size(FontRole::Body, TEXT_PX),
        );
        let from = left + RAIL + PAD[0];
        let mut y = top + PAD[1];
        let wide = |text: &str| measure.measure(text, FontRole::Body, body)[0];
        let quiet = |text: &str| (text.to_owned(), Token::TextSupport, FontRole::Small, small);
        let strong = |line| (line, Token::TextPrimary, FontRole::Body, body);
        let tall = |font, size| measure.measure("Ag", font, size)[1];
        let mut free = pane.bottom - GAP - top - 2.0 * PAD[1] - tall(FontRole::Small, small);
        if self.asks.is_some() {
            free -= tall(FontRole::Small, small) + GAP / 2.0 + BUTTON[0];
        }
        // What is left of a low chart goes to the question first.
        let free = (free / tall(FontRole::Body, body)).max(0.0) as usize;
        let asked = self.asks.as_ref().map_or_else(Vec::new, |asks| {
            let most = free.saturating_sub(1).clamp(1, MAX_LINES);
            wrapped(&asks.text, room, most, wide)
        });
        let most = free.saturating_sub(asked.len()).clamp(1, MAX_LINES);
        let mut rows = vec![quiet(&self.from)];
        rows.extend(
            wrapped(&self.text, room, most, wide)
                .into_iter()
                .map(strong),
        );
        rows.extend(asked.into_iter().map(strong));
        rows.extend(self.asks.as_ref().map(|asks| quiet(&asks.note)));
        let mut words = Vec::new();
        for (text, ink, font, size) in rows {
            let height = measure.measure(&text, font, size)[1];
            let run = TextRun {
                at: [from, y],
                text,
                ink: ink.into(),
                align: Align::TopLeft,
                font,
                size,
            };
            y += height;
            words.push(ScenePrim::FittedText(run, room));
        }
        let buttons = self.asks.as_ref().map(|asks| {
            let [height, least, air] = BUTTON;
            let (above, most) = (y + GAP / 2.0, (room - GAP) / 2.0);
            let mut free = from;
            let boxes = asks.buttons.each_ref().map(|word| {
                let width = (wide(word) + 2.0 * air).max(least).min(most);
                let at = [free, above, free + width, above + height];
                free = at[2] + GAP;
                at
            });
            for (at, word) in boxes.iter().zip(&asks.buttons) {
                words.extend(button(*at, word, body, around.pointer));
            }
            y = above + height;
            boxes
        });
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
        Some(Laid {
            prims,
            card,
            buttons,
        })
    }
}

/// Whether the `pointer` is in the box `at`.
fn holds([left, top, right, bottom]: [f32; 4], pointer: Option<[f32; 2]>) -> bool {
    pointer.is_some_and(|[x, y]| (left..=right).contains(&x) && (top..=bottom).contains(&y))
}

/// A button saying `word` in `at`, lit under the `pointer`.
fn button(at: [f32; 4], word: &str, size: f32, pointer: Option<[f32; 2]>) -> [ScenePrim; 2] {
    let [left, top, right, bottom] = at;
    let lit = holds(at, pointer);
    let fill = if lit {
        Token::BareHover
    } else {
        Token::Control
    };
    let edge = Stroke {
        width: 1.0,
        ink: if lit { Token::Accent } else { Token::Border }.into(),
    };
    let run = TextRun {
        at: [f32::midpoint(left, right), f32::midpoint(top, bottom)],
        text: word.to_owned(),
        ink: Token::TextPrimary.into(),
        align: Align::Centre,
        font: FontRole::Body,
        size,
    };
    [
        ScenePrim::Plate(at, [4.0; 4], fill.into(), Some(edge)),
        ScenePrim::FittedText(run, right - left - GAP),
    ]
}

/// `text` broken between words into lines of at most `room`, the rest of it on
/// the last of `most`.
fn wrapped(text: &str, room: f32, most: usize, wide: impl Fn(&str) -> f32) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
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
    // The card stands on the focused chart, which may be another one.
    let card = card.filter(|card| {
        let beside = card.left >= pane.right || card.right <= pane.left;
        !beside && card.top < pane.bottom && card.bottom > pane.top
    });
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
