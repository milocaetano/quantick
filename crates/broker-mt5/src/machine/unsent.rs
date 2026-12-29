//! An exit that was refused or ended unsent stands in the reconcile report until
//! the trader acknowledges it or a later exit is carried out: one per account
//! name and symbol.

use quantick_trading::reconcile::{Mismatch, MismatchKind};
use quantick_trading::{EntryKind, TradeMode, VenueEvent};

use super::BrokerCore;
use super::left::AssetKey;

/// The account's name, if it was known, and the symbol.
pub(super) type ExitKey = (Option<(u64, String, TradeMode)>, String);

impl BrokerCore {
    fn exit_key(&self, of: Option<AssetKey>) -> ExitKey {
        of.map_or(
            (None, self.config.symbol.clone()),
            |(login, server, mode, symbol)| (Some((login, server, mode)), symbol),
        )
    }

    /// Keep that an exit of `of` was not carried out, and why.
    pub(super) fn keep_unsent(&mut self, of: Option<AssetKey>, said: String) {
        self.recon.revision += 1;
        let of = self.exit_key(of);
        self.unsent.insert(of, said);
    }

    /// A flatten cancels orders here: a stop may be one of them.
    pub(super) fn stops_go(&mut self) {
        let here = self.exit_key(self.view_key());
        self.recon.revision += u64::from(self.stopless.insert(here));
    }

    /// Whether there is proof that nothing is open here: no stop is missing
    /// then, unless an order still on its way may open something.
    pub(super) fn note_flat(&mut self) -> bool {
        let flat = !self.may_be_open() && self.position_proven();
        if flat && !self.exit_waits() && self.unsettled().next().is_none() {
            let here = self.exit_key(self.view_key());
            self.stopless.remove(&here);
        }
        flat
    }

    /// Whether a stop rests here that no cancel is on its way for.
    fn has_stop(&self) -> bool {
        self.book.position().is_some_and(|open| {
            open.stop_loss.is_some()
                || (self.working.iter()).any(|order| {
                    order.kind == EntryKind::Stop
                        && order.side != open.side
                        && !self.cancel_sent(order.id)
                })
        })
    }

    pub(super) fn unsent_exits(&self) -> impl Iterator<Item = Mismatch> + '_ {
        let here = self.exit_key(self.view_key());
        self.unsent.iter().map(move |(of, said)| Mismatch {
            symbol: of.1.clone(),
            ticket: None,
            kind: MismatchKind::ExitUnsent {
                account: of.0.as_ref().map(|name| name.0),
                said: said.clone(),
                cancels: self.stopless.contains(of) && !(*of == here && self.has_stop()),
            },
        })
    }

    /// A close goes out, or nothing is open any more: what was not carried out
    /// here before is over.
    pub(super) fn exit_carried(&mut self) {
        self.loose.dropped = None;
        let here = self.exit_key(self.view_key());
        self.recon.revision += u64::from(self.unsent.remove(&here).is_some());
    }

    /// A press of an exit. What was not carried out before stands until a close
    /// goes out, or there is proof that nothing is open.
    pub(crate) fn press(
        &mut self,
        act: impl FnOnce(&mut Self) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        let events = act(self);
        if self.exit_waits() {
            self.loose.dropped = None;
        }
        if self.note_flat() {
            self.exit_carried();
        }
        events
    }
}
