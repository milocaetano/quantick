//! What the account says in the window's one toast: its words, and what they
//! ask of the trader. A broker event gets its kind here, where its words are
//! written; nothing downstream reads the words to decide.

use quantick_trading::broker::UNCLEAR_CLOSE;
use quantick_trading::{RejectReason, VenueNotice};

use super::unclear_close::{CLOSE_WARNING, HALF_WARNING, REVERSE_WARNING};

/// What a toast asks of the trader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    /// Something to know: it waits behind an Undo on screen.
    Note,
    /// The same press sends while this is on screen, so it is shown at once.
    PressAgain,
}

/// One toast of the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountNotice {
    pub kind: ToastKind,
    pub words: String,
}

impl ToastKind {
    /// No catch-all: a new notice says here what it asks.
    pub(super) fn of_notice(notice: &VenueNotice) -> Self {
        match notice {
            VenueNotice::ClosedBeside { covered, .. } if !covered.is_zero() => Self::PressAgain,
            VenueNotice::ClosedBeside { .. }
            | VenueNotice::Acknowledged { .. }
            | VenueNotice::ResetLeftOpen { .. }
            | VenueNotice::LinkLost
            | VenueNotice::LinkRestored
            | VenueNotice::AccountChanged
            | VenueNotice::AccountRefused(_)
            | VenueNotice::OutcomeUnknown { .. }
            | VenueNotice::NotSent { .. }
            | VenueNotice::OtherAccount { .. }
            | VenueNotice::CancelNotSent { .. }
            | VenueNotice::ExitWaits
            | VenueNotice::CloseWhileChanging
            | VenueNotice::ExitDropped
            | VenueNotice::ExitCut { .. }
            | VenueNotice::FlattenCancelsByHand
            | VenueNotice::UnattributedClose { .. }
            | VenueNotice::CloseNotCounted
            | VenueNotice::SecondClose
            | VenueNotice::ReversedBeside
            | VenueNotice::CloseTurned { .. }
            | VenueNotice::AdoptedAtConnect { .. } => Self::Note,
        }
    }

    /// The same for a refusal: over an unclear close its sentence is the
    /// pressed button's warning.
    pub(super) fn of_refusal(reason: &RejectReason) -> Self {
        match reason {
            RejectReason::Blocked(
                UNCLEAR_CLOSE | CLOSE_WARNING | HALF_WARNING | REVERSE_WARNING,
            ) => Self::PressAgain,
            RejectReason::Blocked(_)
            | RejectReason::NoMarketPrice
            | RejectReason::QuantityNotPositive
            | RejectReason::PriceNotPositive
            | RejectReason::LimitOnWrongSide(_)
            | RejectReason::StopOnWrongSide(_)
            | RejectReason::CancelAtOnWrongSide(_)
            | RejectReason::StopLossOnWrongSide(_)
            | RejectReason::TakeProfitOnWrongSide(_)
            | RejectReason::LadderWithoutStop
            | RejectReason::NoPosition
            | RejectReason::UnknownOrder(_)
            | RejectReason::Venue { .. }
            | RejectReason::Unclear { .. }
            | RejectReason::KillHalted
            | RejectReason::KillCloses => Self::Note,
        }
    }
}

#[cfg(test)]
#[path = "notice_tests.rs"]
mod tests;
