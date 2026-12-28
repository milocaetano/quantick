//! An exit that was refused or ended unsent stands in the reconcile report until
//! the trader acknowledges it or a later exit is carried out.

use quantick_trading::VenueEvent;
use quantick_trading::reconcile::{Mismatch, MismatchKind};

use super::BrokerCore;
use super::left::AssetKey;

impl BrokerCore {
    /// Whether a flatten took the orders off before the exit of `of` that stands
    /// here, if one does.
    fn stands(&mut self, of: Option<&AssetKey>) -> Option<&mut bool> {
        let symbol = of.map_or(&self.config.symbol, |of| &of.2);
        let old = self.unsent.as_mut().filter(|old| old.symbol == *symbol)?;
        match &mut old.kind {
            MismatchKind::ExitUnsent {
                account, cancels, ..
            } if *account == of.map(|of| of.0) => Some(cancels),
            _ => None,
        }
    }

    /// Keep that an exit of `of` was not carried out, and why. A flatten
    /// `cancels` the resting orders first.
    pub(super) fn keep_unsent(&mut self, of: Option<AssetKey>, said: String, cancels: bool) {
        self.recon.revision += 1;
        let waits = self.exit.as_ref().is_some_and(|exit| exit.orders);
        let before = self.stands(of.as_ref()).is_some_and(|cancels| *cancels);
        let (account, symbol) =
            of.map_or((None, self.config.symbol.clone()), |of| (Some(of.0), of.2));
        self.unsent = Some(Mismatch {
            symbol,
            ticket: None,
            kind: MismatchKind::ExitUnsent {
                account,
                said,
                cancels: cancels || waits || before,
            },
        });
    }

    /// A close goes out, or nothing is open any more: an exit of this account and
    /// symbol that was not carried out is over.
    pub(super) fn exit_carried(&mut self) {
        let here = self.view_key();
        if let Some(cancels) = self.stands(here.as_ref()).copied() {
            self.unsent = None;
            self.recon.revision += 1;
            // The stops a flatten took off are not back because he presses Close.
            self.flattens |= cancels;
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
        let here = self.view_key();
        if (events.iter()).any(|event| matches!(event, VenueEvent::Rejected(_))) {
            self.flattens = before;
        } else if !self.may_be_open() && self.position_proven() {
            self.exit_carried();
        } else if cancels
            && let Some(gone) = self.stands(here.as_ref())
            && !std::mem::replace(gone, true)
        {
            self.recon.revision += 1;
        }
        events
    }
}
