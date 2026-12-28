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

    /// A press of an exit, a flatten if it `cancels`. One that is carried out or
    /// waits takes the place of an exit that was not.
    pub(crate) fn press(
        &mut self,
        cancels: bool,
        act: impl FnOnce(&mut Self) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        let events = act(self);
        let refused = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
        if !events.iter().any(refused) {
            let (symbol, login) = (&self.config.symbol, self.view_key().map(|key| key.0));
            let old = self.unsent.take_if(|unsent| {
                let of = matches!(unsent.kind, MismatchKind::ExitUnsent { account, .. } if account == login);
                of && unsent.symbol == *symbol
            });
            self.recon.revision += u64::from(old.is_some());
            // The stops a flatten took off are not back because he presses Close.
            let gone =
                |old: Mismatch| matches!(old.kind, MismatchKind::ExitUnsent { cancels: true, .. });
            self.flattens = cancels || old.is_some_and(gone);
        }
        events
    }
}
