//! What a flow-pane side says about its data: how far it reaches and, on the tape,
//! whether more is coming. Each side says it in its header plate's tooltip; nothing
//! is printed inside the chart.
//! The clock is the market's, told by the caller, and the status is the word
//! [`crate::connection_state::Link`] speaks, so a blip the other surfaces keep
//! quiet about stays quiet here too. The window only shows the result.

use quantick_engine::civil::TzOffset;

use crate::connection_state::Link;
use crate::geometry::{TimeLabelFormat, time_label};
use crate::market_fold::last_print_ms;
use crate::pane_header::CapsuleSide;
use crate::state::ChartState;

/// The padding across the plates the tape's seam wears.
pub const SIDE_LABEL_PADDING_PX: f32 = 7.0;

const SEPARATOR: &str = " · ";

/// The tape's status word, for a [`Link`] that has one. A source with no
/// transport has none, since nothing could be up or down.
#[must_use]
pub fn status_of(link: Link) -> Option<&'static str> {
    match link {
        Link::Live => Some("live"),
        Link::Quiet => Some("quiet"),
        Link::Attempting => Some("reconnecting"),
        Link::Offline => Some("offline"),
        Link::NoTransport => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideLabel {
    clock: String,
    status: Option<&'static str>,
}

impl SideLabel {
    /// The label of a flow-pane side, reading how far its data reaches: the
    /// newest bar's close on the trail, the newest print's time on the tape. A
    /// time pane has none.
    #[must_use]
    pub fn of(
        side: CapsuleSide,
        state: &ChartState,
        tz: TzOffset,
        link: Option<Link>,
    ) -> Option<Self> {
        match side {
            CapsuleSide::Candles => {
                let bar = state.partial().or_else(|| state.bars().last());
                Some(Self::trail(bar.map(|bar| bar.close_time), tz))
            }
            CapsuleSide::Tape => Some(Self::tape(last_print_ms(state), tz, link)),
            CapsuleSide::Time => None,
        }
    }

    /// The candles side, its bars reaching `last_ms`.
    #[must_use]
    pub fn trail(last_ms: Option<i64>, tz: TzOffset) -> Self {
        Self {
            clock: clock("bars", last_ms, tz),
            status: None,
        }
    }

    /// The tape, its prints reaching `last_ms`, the feed speaking `link`.
    #[must_use]
    pub fn tape(last_ms: Option<i64>, tz: TzOffset, link: Option<Link>) -> Self {
        Self {
            clock: clock("prints", last_ms, tz),
            status: link.and_then(status_of),
        }
    }

    /// The label as one string: the clock, then the status word.
    #[must_use]
    pub fn text(&self) -> String {
        match self.status {
            Some(status) => format!("{}{SEPARATOR}{status}", self.clock),
            None => self.clock.clone(),
        }
    }
}

/// `bars to HH:MM:SS`, or the plain fact that there is nothing yet.
fn clock(what: &str, last_ms: Option<i64>, tz: TzOffset) -> String {
    last_ms.map_or_else(
        || format!("no {what}"),
        |ms| format!("{what} to {}", time_label(ms, tz, TimeLabelFormat::Full)),
    )
}

#[cfg(test)]
#[path = "side_label_tests.rs"]
mod side_label_tests;
