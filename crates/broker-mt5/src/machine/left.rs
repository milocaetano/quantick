//! What was known of an asset when the venue stopped reading it: left for
//! another symbol, or logged out. Back on the same account and asset, only
//! deals seen by then are old; newer ones are booked against the position
//! they close.

use std::collections::{BTreeMap, BTreeSet};

use quantick_trading::Position;
use rust_decimal::Decimal;

use super::BrokerCore;

/// One view per login, server and symbol. In memory: a new run starts none.
pub(super) type LeftViews = BTreeMap<(u64, String, String), LeftView>;

#[derive(Debug)]
pub(super) struct LeftView {
    seen: BTreeSet<u64>,
    position: Option<Position>,
    ticket: Option<u64>,
    booked: Decimal,
    held: BTreeMap<u64, Decimal>,
    /// A position or an order was open there, and no list since lacked it.
    open: bool,
}

impl BrokerCore {
    fn view_key(&self) -> Option<(u64, String, String)> {
        let account = self.known_account.as_ref()?;
        let symbol = self.config.symbol.clone();
        Some((account.login, account.server.clone(), symbol))
    }

    /// Keep this asset's view. Logged out, or in again and not read yet, there
    /// is none to keep: the one from before the log-out stands.
    pub(super) fn remember_view(&mut self) {
        let reading = self.deals.reread.is_some() || self.deals.relisted;
        if self.account.is_none() || !self.deals.baselined || reading {
            return;
        }
        let Some(key) = self.view_key() else { return };
        let view = LeftView {
            seen: self.deals.seen.clone(),
            position: self.book.position().cloned(),
            ticket: self.position_ticket,
            booked: self.recon.booked,
            held: self.recon.held.clone(),
            open: self.book.position().is_some()
                || !(self.working.is_empty() && self.entries.is_empty() && self.closing.is_empty()),
        };
        self.left.insert(key, view);
    }

    /// The account was listed: what is open elsewhere is what it says.
    pub(super) fn listed_open_on(&mut self, symbols: BTreeSet<String>) {
        if let Some(account) = &self.known_account {
            for ((login, server, symbol), view) in &mut self.left {
                if *login == account.login && *server == account.server {
                    view.open = symbols.contains(symbol);
                }
            }
        }
        self.recon.listed = symbols;
    }

    /// Whether something of its own is open on `symbol`: as the account was
    /// last listed, or as the symbol was left.
    #[must_use]
    pub fn own_open_on(&self, symbol: &str) -> bool {
        let left = self.known_account.as_ref().and_then(|account| {
            let key = (account.login, account.server.clone(), symbol.to_owned());
            self.left.get(&key)
        });
        self.recon.listed.contains(symbol) || left.is_some_and(|view| view.open)
    }

    /// Take the kept view back, once the account is known again. Answers
    /// whether there was one.
    pub(super) fn recall_view(&mut self) -> bool {
        let kept = (self.account.is_some().then(|| self.view_key()).flatten())
            .and_then(|key| self.left.remove(&key));
        let Some(view) = kept else { return false };
        self.deals.seen.extend(view.seen);
        self.deals.baselined = true;
        self.book.set_position(view.position);
        self.position_ticket = view.ticket;
        self.recon.booked = view.booked;
        self.recon.held = view.held;
        true
    }
}
