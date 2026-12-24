//! An exit that was not sent because another account is logged in. The trader
//! believes the position closed or protected, and the toast of the account
//! change follows at once: it goes to the popup the lock's close uses.

use quantick_trading::{VenueEvent, VenueNotice};

use super::{LockCloseNotice, PaperAccount};

/// The title of the popup of an exit not sent: what the lock says while it is
/// up is added to it.
pub const EXIT_NOT_SENT: &str = "NOT sent to the broker";

impl PaperAccount {
    /// Keep what `event` says of an exit not sent. An entry stays a toast.
    pub(super) fn note_unsent_exit(&mut self, event: &VenueEvent) {
        if let VenueEvent::Notice(
            notice @ (VenueNotice::OtherAccount { exit: true, .. }
            | VenueNotice::CancelNotSent { .. }),
        ) = event
        {
            let said = format!("{notice}.");
            let exits = &mut self.outbox.unsent_exits;
            if !exits.contains(&said) {
                exits.push(said);
            }
        }
    }

    /// What the popup has to show, once: the exits not sent and the lock's close
    /// that did not go through, in one, as a later popup covers the one shown.
    pub fn take_lock_close(&mut self) -> Option<LockCloseNotice> {
        let close = self.outbox.lock_close.take();
        let mut said = std::mem::take(&mut self.outbox.unsent_exits);
        if said.is_empty() {
            return close;
        }
        said.push(
            "Nothing of this, nor what waited for it, is sent again. A part of the exit may have gone out, and a stop order may already be cancelled: check the position's protection now, and what is open on that account, and press again."
                .to_owned(),
        );
        said.extend(close.map(|close| close.message));
        Some(LockCloseNotice {
            title: EXIT_NOT_SENT.to_owned(),
            message: said.join("\n"),
            update: false,
        })
    }
}
