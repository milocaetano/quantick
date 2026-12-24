//! What was known of an asset when the venue stopped reading it: left for
//! another symbol, or logged out. Back on the same account and asset, only
//! deals seen by then are old; newer ones are booked against the position
//! they close.

use std::collections::{BTreeMap, BTreeSet};

use quantick_trading::Position;
use rust_decimal::Decimal;

use super::{BrokerCore, Pending, exit::Closing, net_of};

/// A login, its server and a symbol.
pub(super) type AssetKey = (u64, String, String);

/// One view per asset. In memory: a new run starts none.
pub(super) type LeftViews = BTreeMap<AssetKey, LeftView>;

#[derive(Debug)]
pub(super) struct LeftView {
    seen: BTreeSet<u64>,
    unbased: bool,
    position: Option<Position>,
    ticket: Option<u64>,
    booked: Decimal,
    made: Option<Position>,
    pub(super) closing: BTreeMap<u64, Closing>,
    pub(super) close_tickets: BTreeSet<u64>,
    held: BTreeMap<u64, Decimal>,
    /// A position or an order was open there, and no list since lacked it.
    open: bool,
    /// The net position there as the account was last listed.
    net: Decimal,
    /// That net as it was when its deals were last asked for.
    asked: Decimal,
}

impl BrokerCore {
    pub(super) fn key_of(&self, symbol: &str) -> Option<AssetKey> {
        let account = self.known_account.as_ref()?;
        Some((account.login, account.server.clone(), symbol.to_owned()))
    }

    pub(super) fn view_key(&self) -> Option<AssetKey> {
        self.key_of(&self.config.symbol)
    }

    /// Keep this asset's view. Logged out, or in again and not read yet, there
    /// is none to keep: the one from before the log-out stands.
    pub(super) fn remember_view(&mut self) {
        let reading = self.deals.reread.is_some() || self.deals.relisted;
        if self.account.is_none() || !self.deals.baselined || reading {
            return;
        }
        let Some(key) = self.view_key() else { return };
        let net = net_of(self.book.position());
        let view = LeftView {
            seen: self.deals.seen.clone(),
            unbased: self.deals.unbased,
            position: self.book.position().cloned(),
            ticket: self.position_ticket,
            booked: self.recon.booked,
            made: self.recon.made.clone(),
            closing: self.closing.clone(),
            close_tickets: self.close_tickets.clone(),
            held: self.recon.held.clone(),
            open: self.may_be_open()
                || !(self.working.is_empty() && self.entries.is_empty() && self.closing.is_empty()),
            net,
            asked: net,
        };
        self.left.insert(key, view);
    }

    /// The account was listed: what is open elsewhere is what it says.
    pub(super) fn listed_open_on(&mut self) {
        let own = &self.recon.elsewhere;
        if let Some(account) = &self.known_account {
            for ((login, server, symbol), view) in &mut self.left {
                if *login == account.login && *server == account.server {
                    let line = own.iter().find(|line| line.symbol == *symbol);
                    view.open = line.is_some();
                    view.net = line
                        .map_or(Some(Decimal::ZERO), |line| line.net_volume)
                        .unwrap_or(view.net);
                }
            }
        }
        self.recon.listed = own.iter().map(|line| line.symbol.clone()).collect();
    }

    /// Whether something of its own is open on `symbol`: as the account was
    /// last listed, or as the symbol was left.
    #[must_use]
    pub fn own_open_on(&self, symbol: &str) -> bool {
        let left = self.key_of(symbol).and_then(|key| self.left.get(&key));
        self.recon.listed.contains(symbol) || left.is_some_and(|view| view.open)
    }

    /// Whether a close on `symbol` is on its way, or its deals and its position
    /// do not agree yet: its result is not counted.
    #[must_use]
    pub fn exit_unread_on(&self, symbol: &str) -> bool {
        let Some(key) = self.key_of(symbol) else {
            return false;
        };
        let unanswered = (self.requests.values())
            .any(|r| matches!(&r.pending, Pending::Close { of, .. } if of.as_ref() == Some(&key)));
        let settled = match self.left.get(&key) {
            Some(view) => all_filled(&view.closing) && view.net == view.booked,
            None if symbol == self.config.symbol && self.position_unknown() => false,
            None if symbol != self.config.symbol || !self.deals.baselined => true,
            None => all_filled(&self.closing) && net_of(self.book.position()) == self.recon.booked,
        };
        unanswered || !settled
    }

    /// Whether something filled on `symbol` since it was left or last read,
    /// and nothing here would be lost by going there for its deals.
    #[must_use]
    pub fn unread_fill_on(&self, symbol: &str) -> bool {
        let asking = self
            .requests
            .values()
            .any(|r| r.pending.request().is_some());
        let busy = asking || self.in_flight() > 0 || self.exit_unread_on(&self.config.symbol);
        let view = self.key_of(symbol).and_then(|key| self.left.get(&key));
        self.is_read()
            && !busy
            && view.is_some_and(|view| view.net != view.booked && view.net != view.asked)
    }

    /// The deals of the symbol now watched are asked for.
    pub(super) fn ask_view(&mut self) {
        if let Some(view) = self.view_key().and_then(|key| self.left.get_mut(&key)) {
            view.asked = view.net;
        }
    }

    /// Take the kept view back, once the account is known again. Answers
    /// whether there was one.
    pub(super) fn recall_view(&mut self) -> bool {
        let kept = (self.account.is_some().then(|| self.view_key()).flatten())
            .and_then(|key| self.left.remove(&key));
        let Some(view) = kept else { return false };
        self.deals.seen.extend(view.seen);
        self.deals.baselined = true;
        self.deals.unbased = view.unbased;
        self.book.set_position(view.position);
        self.position_ticket = view.ticket;
        self.recon.booked = view.booked;
        self.recon.made = view.made;
        self.closing.extend(view.closing);
        self.close_tickets.extend(view.close_tickets);
        self.recon.held = view.held;
        true
    }
}

/// Whether the next state holds all of these closes.
fn all_filled(closing: &BTreeMap<u64, Closing>) -> bool {
    closing.values().all(|close| close.filled)
}
