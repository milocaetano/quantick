//! An exit that was refused or ended unsent stands in the reconcile report until
//! the trader acknowledges it or presses again.

use quantick_trading::VenueEvent;
use quantick_trading::reconcile::{Mismatch, MismatchKind};

use super::BrokerCore;
use super::left::AssetKey;

impl BrokerCore {
    /// Keep that an exit of `of` was not carried out, and why. A flatten
    /// `cancels` the resting orders first.
    pub(super) fn keep_unsent(&mut self, of: Option<AssetKey>, said: String, cancels: bool) {
        self.recon.revision += 1;
        let cancels = cancels || self.exit.as_ref().is_some_and(|exit| exit.orders);
        let (account, symbol) =
            of.map_or((None, self.config.symbol.clone()), |of| (Some(of.0), of.2));
        self.unsent = Some(Mismatch {
            symbol,
            ticket: None,
            kind: MismatchKind::ExitUnsent {
                account,
                said,
                cancels,
            },
        });
    }

    /// A press of an exit, a flatten if it `cancels`. One that sends a close or
    /// waits takes the place of an exit that was not carried out, and so does one
    /// with proof that nothing is open.
    pub(crate) fn press(
        &mut self,
        cancels: bool,
        act: impl FnOnce(&mut Self) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        let last = |core: &Self| core.closes.last_key_value().map(|(number, _)| *number);
        let before = last(self);
        let events = act(self);
        let refused = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
        if events.iter().any(refused) {
            return events;
        }
        let closed = !self.may_be_open() && self.position_proven();
        let done = last(self) > before || self.exit_waits() || closed;
        let login = self.view_key().map(|key| key.0);
        self.flattens = cancels;
        if let Some(Mismatch { symbol, kind, .. }) = &mut self.unsent
            && let MismatchKind::ExitUnsent {
                account,
                cancels: gone,
                ..
            } = kind
            && *account == login
            && *symbol == self.config.symbol
        {
            // The stops a flatten took off are not back because he presses Close.
            *gone |= cancels;
            self.flattens = *gone;
            self.recon.revision += 1;
            if done {
                self.unsent = None;
            }
        }
        events
    }
}
