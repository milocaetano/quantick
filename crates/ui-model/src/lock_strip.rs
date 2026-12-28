//! The strip at the top of a chart that says what a lock script said of its last
//! orders: the words, how much they matter and the place. The app paints it.
//!
//! It stands over the chart and never over a control: BUY and SELL are in the
//! toolbar above the chart, and the position card with its Close and Reverse, the
//! banner of the trading lock's files and an agent's popup keep their place.

use quantick_chart::geometry::PixelRect;
use quantick_engine::civil::{ClockPrecision, TzOffset, fmt_clock};
use quantick_paper::plugin_api::notices::Level;
use quantick_session::lock_notices::LockNotices;

/// Between the strip and whatever is beside or above it.
pub const GAP: f32 = 8.0;
/// The widest it gets.
pub const MAX_WIDTH: f32 = 560.0;
/// Kept free at the pane's left for the position card, whether one is up or not,
/// so that the strip stays where it is when a fill opens it.
const CARD_ROOM: f32 = 320.0;
/// Narrower than this beside that room, it goes under the card.
const LEAST_BESIDE: f32 = 320.0;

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

/// Where the strip's left, top and width go in `pane`, the one that owns order
/// entry: beside the position `card`'s room, or under the card in a narrow pane;
/// always below those of `above` it would touch.
#[must_use]
pub fn place(pane: PixelRect, card: Option<PixelRect>, above: &[PixelRect]) -> [f32; 3] {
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
