//! The health lines the order-flow settings panel prints at the foot of its
//! L2 and Bubbles sections: plain formatting of what the engine published,
//! kept beside it rather than in the UI crate.

use quantick_orderbook::BookLevel;
use rust_decimal::Decimal;

use quantick_orderflow::engine::{BookPublished, OrderflowHealth};
use quantick_orderflow::{BookHeld, HeldLimit};

/// What the "book now" line reads from.
pub const BOOK_NOW_HOVER: &str =
    "Best resting bid and ask of the live book, read from the published ladder.";

/// Why some contracts are not drawn.
pub const FLOORED_HOVER: &str = concat!(
    "the minimum-quantity setting under bubble visuals. It is the ",
    "only thing left that keeps contracts off the canvas, so it says ",
    "how many - in contracts, not in dots, because what matters is ",
    "the size of what is missing. Set it to zero to draw everything",
);

/// What a merged mark stands for.
pub const FOLDED_HOVER: &str = concat!(
    "the frame draws a bounded number of bubbles, split between ",
    "the candles and the tape so neither can crowd the other out. ",
    "Over that budget the marks merge - the candles fold their ",
    "smallest together, the tape folds its oldest - and a merged ",
    "bubble carries the exact summed quantity and says how many ",
    "marks it stands for. A fold never crosses a side, a pane or a ",
    "bar, so a frame with more of those than it has budget draws ",
    "the extra marks instead. Nothing is discarded",
);

/// The L2 section's health lines, top to bottom: the capture and its
/// levels, the live book and its ladder while one is published, what the
/// history holds and the range the map is drawn at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookHealthWords {
    pub levels: String,
    pub book_now: Option<String>,
    pub ladder: Option<String>,
    pub retained: String,
    pub range: String,
}

impl BookHealthWords {
    #[must_use]
    pub fn of(published: &BookPublished) -> Self {
        let health = &published.health;
        let side = |level: Option<BookLevel>| match level {
            Some(level) => format!("{} × {}", level.price(), level.quantity()),
            None => "—".to_owned(),
        };
        let ladder = published.ladder.as_deref();
        let book_now = ladder.map(|ladder| {
            let spread = match (ladder.best_bid, ladder.best_ask) {
                (Some(bid), Some(ask)) => (ask.price() - bid.price()).to_string(),
                _ => "—".to_owned(),
            };
            let (bid, ask) = (side(ladder.best_bid), side(ladder.best_ask));
            format!("book now: bid {bid} · ask {ask} · spread {spread}")
        });
        Self {
            levels: format!(
                "{} · {} bid / {} ask levels",
                published.status.label(),
                health.bid_levels,
                health.ask_levels
            ),
            book_now,
            ladder: ladder.map(|ladder| {
                let (bids, asks) = (ladder.bids.len(), ladder.asks.len());
                format!("ladder holds {bids} bids / {asks} asks in view")
            }),
            retained: format!(
                "{} · {} runs · {:.1} MiB · projection {:.1} ms",
                held_words(health.book_held),
                health.archived_runs + health.active_levels,
                health.history_bytes as f64 / (1024.0 * 1024.0),
                health.projection_ms
            ),
            range: format!(
                "effective range {} · {}× base",
                health.effective_grouping, health.effective_grouping_multiple
            ),
        }
    }
}

/// How long the book goes back and why no further.
fn held_words(held: Option<BookHeld>) -> String {
    let Some(held) = held else {
        return "no book held".to_owned();
    };
    let minutes = held.span_ms / 60_000;
    let limit = match held.limit {
        HeldLimit::Start => "all since capture began",
        HeldLimit::Retention => "limit: retention min",
        HeldLimit::Memory => "limit: memory for one book",
    };
    format!("book goes back {minutes} min ({limit})")
}

/// The Bubbles section's health lines: what the projection drew, and what
/// it left out - each of those only when there is any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BubbleHealthWords {
    pub projected: String,
    pub floored: Option<String>,
    pub folded: Option<String>,
}

impl BubbleHealthWords {
    #[must_use]
    pub fn of(health: &OrderflowHealth, show_aggressions: bool) -> Self {
        // The projection carries clusters whether or not the bubble layer
        // draws them - the live strip reads the same ones. Calling them
        // "bubbles" while none is on screen would report a layer that is off.
        let noun = if show_aggressions {
            "bubbles"
        } else {
            "clusters (bubble layer off)"
        };
        Self {
            projected: format!(
                "{} {noun} projected · {} aggressions retained",
                health.projection_aggressions, health.aggression_count
            ),
            floored: (health.floored_quantity > Decimal::ZERO).then(|| {
                let floored = health.floored_quantity;
                format!("{floored} contracts below your display floor are not drawn")
            }),
            folded: (health.folded_aggressions > 0).then(|| {
                let folded = health.folded_aggressions;
                format!("{folded} marks merged into a neighbour to fit the frame")
            }),
        }
    }
}

#[cfg(test)]
#[path = "health_words_tests.rs"]
mod health_words_tests;
