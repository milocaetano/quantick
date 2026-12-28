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

    /// A close goes out, or nothing is open any more: an exit of this account and
    /// symbol that was not carried out is over.
    pub(super) fn exit_carried(&mut self) {
        let login = self.view_key().map(|key| key.0);
        let old = self.unsent.take_if(|old| {
            let of =
                matches!(old.kind, MismatchKind::ExitUnsent { account, .. } if account == login);
            of && old.symbol == self.config.symbol
        });
        if let Some(old) = old {
            self.recon.revision += 1;
            // The stops a flatten took off are not back because he presses Close.
            self.flattens |= matches!(old.kind, MismatchKind::ExitUnsent { cancels: true, .. });
        }
    }

    /// A press of an exit, a flatten if it `cancels`. What was not carried out
    /// before stands until this one is.
    pub(crate) fn press(
        &mut self,
        cancels: bool,
        act: impl FnOnce(&mut Self) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        let before = std::mem::replace(&mut self.flattens, cancels);
        let events = act(self);
        if (events.iter()).any(|event| matches!(event, VenueEvent::Rejected(_))) {
            self.flattens = before;
        } else if !self.may_be_open() && self.position_proven() {
            self.exit_carried();
        } else if let (true, Some(Mismatch { kind, .. })) = (cancels, &mut self.unsent)
            && let MismatchKind::ExitUnsent { cancels, .. } = kind
        {
            self.recon.revision += u64::from(!*cancels);
            *cancels = true;
        }
        events
    }
}
