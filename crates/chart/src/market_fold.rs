//! The market-closed hold: a tape with nothing to say goes away by itself and
//! comes back with the first print. Decided here from what the feed reports, so
//! a replay, which has no transport to go quiet, never holds; the lane only
//! holds the answer ([`MarketHold`]). The hold is a display over the lane
//! ([`LiveLaneStyle::shown_view`]): it writes neither the view nor the share a
//! workspace saves, so the first print brings back what was showing.

use quantick_appearance::scene::{Align, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_orderflow::tape_clock::TapeHold;
use quantick_orderflow::{LaneSide, LaneView, LiveLaneStyle, MarketHold};

use quantick_engine::civil::TzOffset;

use crate::connection_state::{Book, ConnectionState, Link};
use crate::geometry::{TimeLabelFormat, time_label};
use crate::state::ChartState;

/// What one step of [`next_hold`] decides from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketFacts {
    /// The stored view: the hold starts only beside the candles.
    pub view: LaneView,
    pub link: Link,
    /// The asset's "Fold the tape while the market is closed".
    pub setting: bool,
    /// When the last print arrived; the clock is the tracker's, compared and
    /// never read.
    pub last_data_at: Option<i64>,
}

fn says_closed(link: Link) -> bool {
    matches!(link, Link::Quiet | Link::Offline)
}

/// The hold after this frame's facts. Reads the feed's link, not the spoken
/// one, because a blip (always Attempting) neither starts nor ends a hold or a
/// spell. Starts beside the candles when the link says Quiet or Offline, the
/// setting is on and no hand opened the tape during this closed spell. Ends at
/// the first print, not at a change of link, so Offline to Attempting does not
/// flicker; also with the setting off, a view change or a source with no
/// transport. A hand's word ([`MarketHold::stand_down`]) holds it off until the
/// next entry; the feed's retries inside a spell are not an entry.
#[must_use]
pub fn next_hold(hold: MarketHold, facts: MarketFacts) -> MarketHold {
    let printed = facts.last_data_at.is_some() && facts.last_data_at != hold.seen_print_at;
    let closed = says_closed(facts.link);
    let entered = closed && !hold.closed_spell;
    let stood_down = hold.stood_down && !entered;
    let may_hold = facts.setting
        && facts.view == LaneView::Beside
        && !printed
        && facts.link != Link::NoTransport;
    MarketHold {
        held: may_hold && (hold.held || (closed && !stood_down)),
        // A retry keeps the last word.
        offline: match facts.link {
            Link::Offline => true,
            Link::Quiet | Link::Live => false,
            Link::Attempting | Link::NoTransport => hold.offline,
        },
        stood_down,
        closed_spell: match facts.link {
            Link::Quiet | Link::Offline => true,
            Link::Attempting => hold.closed_spell && !printed,
            Link::Live | Link::NoTransport => false,
        },
        seen_print_at: facts.last_data_at,
    }
}

/// [`next_hold`] over a lane as it stands, with the feed as the tracker has it.
#[must_use]
pub fn next_for(lane: &LiveLaneStyle, feed: ConnectionState) -> MarketHold {
    next_hold(
        lane.market_hold,
        MarketFacts {
            view: lane.view(),
            link: feed.link,
            setting: lane.fold_market_closed,
            last_data_at: feed.last_data_at,
        },
    )
}

/// When the newest print traded: the tape's own, which is what a clock about
/// prints reads. A bar's close stands in only with no tape retained.
#[must_use]
pub fn last_print_ms(state: &ChartState) -> Option<i64> {
    let tape = state.trades().last().map(|print| print.timestamp_ms);
    tape.or_else(|| {
        let bar = state.partial().or_else(|| state.bars().last());
        bar.map(|bar| bar.close_time)
    })
}

/// The price the chart stands at now: the forming bar's close, else the
/// last closed bar's; none for an empty chart or a close `f64` cannot hold.
#[must_use]
pub fn last_price(state: &ChartState) -> Option<f64> {
    use rust_decimal::prelude::ToPrimitive;
    let bar = state.partial().or_else(|| state.bars().last())?;
    bar.close.to_f64().filter(|price| price.is_finite())
}

/// Whether nothing is coming to the tape, by the link as it is spoken
/// ([`crate::connection_state::ConnectionTracker::spoken_link`]). A blip over a
/// live tape still says Live, so its window never rewinds. An attempt not yet
/// spoken with no word to keep is nothing coming too, so a dead feed's retries
/// do not walk a held window on and back.
fn nothing_coming(spoken: Option<Link>) -> bool {
    spoken.is_none_or(|link| matches!(link, Link::Quiet | Link::Attempting | Link::Offline))
}

/// Whether the tape on screen gets the seam: it shows beside or alone, and the
/// link says nothing is coming or its book is held ([`book_held_at`]).
#[must_use]
pub fn seam_shown(shown_view: LaneView, spoken: Option<Link>, held_at: Option<i64>) -> bool {
    shown_view.shows(LaneSide::Tape) && (nothing_coming(spoken) || held_at.is_some())
}

/// What holds the tape's window this frame: `None` on a link delivering prints, so
/// a live tape moves exactly as it did, and on a replay. The window is asked for
/// only when it holds: working it out costs a sort, every frame of a live tape.
#[must_use]
pub fn tape_hold(
    spoken: Option<Link>,
    state: &ChartState,
    window_ms: impl FnOnce() -> i64,
) -> Option<TapeHold> {
    if !nothing_coming(spoken) {
        return None;
    }
    Some(TapeHold {
        last_print_ms: last_print_ms(state)?,
        window_ms: window_ms(),
    })
}

/// Where a hold has stopped a book that went on arriving: the cap, when the newest
/// event recorded is past it and the book is synced and drawn. A print-only feed
/// has no event past the cap, as its last print is what the cap is counted from.
#[must_use]
pub fn book_held_at(cap_ms: Option<i64>, newest_event_ms: Option<i64>, book: Book) -> Option<i64> {
    let cap = cap_ms?;
    (book == Book::Synced && newest_event_ms? > cap).then_some(cap)
}

/// The seam's two lines, stacked: its muted line, and under it the one saying so when
/// the heat stops at the cap while the book goes on: a status of "book live" beside
/// heat that has stopped must not read as a book that stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeamWords {
    pub line: Option<String>,
    pub book_held: Option<String>,
}

impl SeamWords {
    /// The two lines top to bottom, as [`seam_plates`] places them.
    #[must_use]
    pub fn lines(&self) -> [Option<&str>; 2] {
        [self.line.as_deref(), self.book_held.as_deref()]
    }
}

#[must_use]
pub fn seam_words(line: Option<&str>, book_held_at: Option<i64>, tz: TzOffset) -> SeamWords {
    SeamWords {
        line: line.map(str::to_owned),
        book_held: book_held_at
            .map(|at| format!("book held at {}", time_label(at, tz, TimeLabelFormat::Full))),
    }
}

/// What the seam leaves between its two plates.
const SEAM_PLATE_GAP_PX: f32 = 2.0;

/// Where each plate's corner stands for lines `widths_px` wide, `[line, book_held]`,
/// centred in the empty part right of the seam and stacked on the side's middle. Each
/// line stands by its own fit; where the side's height has room for one, the book
/// held takes it, being the data-honesty label.
#[must_use]
pub fn seam_plates(
    seam_x: f32,
    right: f32,
    side_y: std::ops::RangeInclusive<f32>,
    widths_px: [Option<f32>; 2],
) -> [Option<(f32, f32)>; 2] {
    const PLATE_PX: f32 = crate::pane_header::CAPSULE_HEIGHT_PX;
    let height = side_y.end() - side_y.start();
    let left = |width: Option<f32>| {
        let words = seam_words_x(seam_x, right, width?)?;
        (height >= PLATE_PX).then_some(words - crate::side_label::SIDE_LABEL_PADDING_PX)
    };
    let (mut line, held) = (left(widths_px[0]), left(widths_px[1]));
    let both_px = 2.0 * PLATE_PX + SEAM_PLATE_GAP_PX;
    if held.is_some() && height < both_px {
        line = None;
    }
    let middle = (side_y.start() + side_y.end()) / 2.0;
    if line.is_some() && held.is_some() {
        let top = middle - both_px / 2.0;
        let under = top + PLATE_PX + SEAM_PLATE_GAP_PX;
        return [line.map(|x| (x, top)), held.map(|x| (x, under))];
    }
    [line, held].map(|left| left.map(|x| (x, middle - PLATE_PX / 2.0)))
}

/// The seam's words: body text this size, on casing plates this round.
const SEAM_WORD_SIZE: f32 = 11.5;
const SEAM_PLATE_ROUNDING: f32 = 3.0;
/// The plate's least room above and below its words.
const SEAM_PLATE_PAD_Y_PX: f32 = 4.0;
/// The seam's dash and the gap after it.
const SEAM_DASH_PX: f32 = 4.0;
const SEAM_GAP_PX: f32 = 5.0;

/// The tape's seam on a side `[left, top, right, bottom]`: an amber dash at the
/// last print `x` once the `spoken` link says nothing is coming, then its lines, each on a casing plate that keeps it
/// readable over heat, where [`seam_plates`] finds them room.
#[must_use]
pub fn seam_scene(
    x: f32,
    [_, top, right, bottom]: [f32; 4],
    spoken: Option<Link>,
    lines: [Option<&str>; 2],
    text: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let dash = Stroke {
        width: 1.0,
        ink: Token::Amber.into(),
    };
    let seam = ScenePrim::Dashed(vec![[x, top], [x, bottom]], dash, SEAM_DASH_PX, SEAM_GAP_PX);
    let sizes =
        lines.map(|line| line.map(|line| text.measure(line, FontRole::Body, SEAM_WORD_SIZE)));
    let corners = seam_plates(
        x,
        right,
        top..=bottom,
        sizes.map(|size| size.map(|[width, _]| width)),
    );
    let mut prims = Vec::from_iter(nothing_coming(spoken).then_some(seam));
    for ((line, size), corner) in lines.into_iter().zip(sizes).zip(corners) {
        let (Some(line), Some([width, height]), Some((left, top))) = (line, size, corner) else {
            continue;
        };
        let pad = crate::side_label::SIDE_LABEL_PADDING_PX;
        let plate_px =
            crate::pane_header::CAPSULE_HEIGHT_PX.max(height + 2.0 * SEAM_PLATE_PAD_Y_PX);
        let plate = [left, top, left + width + 2.0 * pad, top + plate_px];
        prims.push(ScenePrim::Rect(
            plate,
            SEAM_PLATE_ROUNDING,
            Token::Casing.into(),
        ));
        prims.push(ScenePrim::Text(TextRun {
            at: [left + pad, top + plate_px / 2.0],
            text: line.to_owned(),
            ink: Token::TextMuted.into(),
            align: Align::Left,
            font: FontRole::Body,
            size: SEAM_WORD_SIZE,
        }));
    }
    prims
}

/// Where the seam's line starts when it is `words_px` wide: centred in the empty
/// part right of the seam, and only once that part has room to say it.
#[must_use]
pub fn seam_words_x(seam_x: f32, right: f32, words_px: f32) -> Option<f32> {
    let room = right - seam_x;
    (words_px + 2.0 * crate::side_label::SIDE_LABEL_PADDING_PX <= room)
        .then_some(seam_x + (room - words_px) / 2.0)
}

/// Where the seam stands on a tape whose window runs `inset_px` in from `left_px`
/// and `span_px` on to NOW; the oldest visible time when the print is older.
#[must_use]
pub fn seam_x_px(
    (left_px, inset_px, span_px): (f32, f32, f32),
    now_ms: i64,
    print_ms: i64,
    window_ms: i64,
) -> Option<f32> {
    if window_ms <= 0 {
        return None;
    }
    let age = now_ms.saturating_sub(print_ms).max(0) as f64 / window_ms as f64;
    Some(left_px + inset_px + span_px * (1.0 - age.min(1.0)) as f32)
}

/// Where the seam stands on a tape side at `[left, width, height]`, given
/// `(now_ms, print_ms, window_ms)`: the native tape's window sits inside its
/// insets, any other lane's fills the side.
#[must_use]
pub fn tape_seam_x(
    config: &quantick_orderflow::HeatmapConfig,
    [left, width, height]: [f32; 3],
    (now_ms, print_ms, window_ms): (i64, i64, i64),
) -> Option<f32> {
    let (inset, span) = if config.native_tape() {
        let tape = quantick_orderflow::projection::TapeHorizontalGeometry::resolve(
            width,
            height,
            &config.bubbles,
        );
        (tape.inset_px, tape.span_px)
    } else {
        (0.0, width)
    };
    seam_x_px((left, inset, span), now_ms, print_ms, window_ms)
}

#[cfg(test)]
#[path = "market_fold_tests.rs"]
mod market_fold_tests;
