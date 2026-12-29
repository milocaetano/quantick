//! What was known of an asset when the venue stopped reading it: left for
//! another symbol, or logged out. Back on the same account and asset, only
//! deals seen by then are old; newer ones are booked against the position
//! they close.

use std::collections::{BTreeMap, BTreeSet};

use quantick_trading::broker::{Fact, SymbolReadout};
use quantick_trading::{AccountFacts, Position, TradeMode};
use rust_decimal::Decimal;

use super::unsent::ExitKey;
use super::{BrokerCore, OwnElsewhere, Pending, exit::Closing, net_of, proof::Proof};

/// An account's name (login, server, mode: `AccountFacts::same_account`) and a
/// symbol.
pub(super) type AssetKey = (u64, String, TradeMode, String);

/// One view per asset. In memory: a new run starts none.
pub(super) type LeftViews = BTreeMap<AssetKey, LeftView>;

#[derive(Debug)]
pub(super) struct LeftView {
    seen: BTreeSet<u64>,
    unbased: bool,
    position: Option<Position>,
    ticket: Option<u64>,
    booked: Decimal,
    proof: Proof,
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
        let (server, mode) = (account.server.clone(), account.named_mode());
        Some((account.login, server, mode, symbol.to_owned()))
    }

    pub(super) fn view_key(&self) -> Option<AssetKey> {
        self.key_of(&self.config.symbol)
    }

    /// The first mode read under the login and server of `facts`: all that was
    /// kept there before was made without one, under the name of real money,
    /// and is this account's now. Orders in doubt are not moved: they hold
    /// every mode of their login and server.
    pub(super) fn join_unread(&mut self, facts: &AccountFacts) {
        let (login, server, mode) = (facts.login, &facts.server, facts.named_mode());
        let unread = |of: (u64, &String, TradeMode)| of == (login, server, TradeMode::Real);
        let join = |key: &mut AssetKey| {
            if unread((key.0, &key.1, key.2)) {
                key.2 = mode;
            }
        };
        let exit = |mut key: ExitKey| {
            if let Some(of) = &mut key.0
                && unread((of.0, &of.1, of.2))
            {
                of.2 = mode;
            }
            key
        };
        let left = std::mem::take(&mut self.left).into_iter();
        self.left = left
            .map(|(mut key, view)| {
                join(&mut key);
                (key, view)
            })
            .collect();
        let unsent = std::mem::take(&mut self.unsent).into_iter();
        self.unsent = unsent.map(|(key, said)| (exit(key), said)).collect();
        let stopless = std::mem::take(&mut self.stopless).into_iter();
        self.stopless = stopless.map(exit).collect();
        for request in self.requests.values_mut() {
            if let Pending::Close { of: Some(of), .. } = &mut request.pending {
                join(of);
            }
        }
        for of in self.closes.values_mut().filter_map(|sent| sent.of.as_mut()) {
            join(of);
        }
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
            proof: self.recon.proof.clone(),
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
            for ((login, server, mode, symbol), view) in &mut self.left {
                let here = (account.login, &account.server, account.named_mode());
                if (*login, server, *mode) == here {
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

    /// What is known of `symbol`, watched or left.
    #[must_use]
    pub fn readout(&self, symbol: &str) -> SymbolReadout {
        SymbolReadout {
            own_open: self.own_open(symbol),
            exit_unread: self.exit_unread(symbol),
            fill_to_fetch: self.fill_to_fetch(symbol),
        }
    }

    /// As the account was last listed, or as the symbol was left.
    fn own_open(&self, symbol: &str) -> Fact {
        let left = self.key_of(symbol).and_then(|key| self.left.get(&key));
        if self.recon.listed.contains(symbol) || left.is_some_and(|view| view.open) {
            return Fact::Yes;
        }
        // The list leaves the watched symbol out.
        let unlisted = symbol == self.config.symbol;
        if unlisted || !self.is_read() || self.recon.elsewhere_unknown {
            Fact::Unknown
        } else {
            Fact::No
        }
    }

    /// Whether a close on `symbol` is on its way, or its deals and its position
    /// do not agree yet: its result is not counted. `No` before an account is
    /// known, as no close goes out then. One may go out after a log-in and
    /// before its deals are read ([`super::EXIT_WAITS_MS`]): not refused, it is
    /// unread until that read. Settled when last read, it stays `No` while a later
    /// read is missing (logged out, link lost, a list that did not read):
    /// callers hold tabs and entries on `Unknown`.
    fn exit_unread(&self, symbol: &str) -> Fact {
        let Some(key) = self.key_of(symbol) else {
            return Fact::No;
        };
        let unanswered = (self.requests.values())
            .any(|r| matches!(&r.pending, Pending::Close { of, .. } if of.as_ref() == Some(&key)));
        if unanswered {
            return Fact::Yes;
        }
        let watched = symbol == self.config.symbol;
        let settled = match self.left.get(&key) {
            // The view is from before the log-out.
            Some(view) if watched && self.close_unread_since(&view.close_tickets) => false,
            Some(view) => all_filled(&view.closing) && view.net == view.booked,
            None if watched && self.position_unknown() && all_filled(&self.closing) => {
                return Fact::Unknown;
            }
            None if watched && self.position_unknown() => false,
            None if !watched => true,
            None if !self.deals.baselined => !self.close_unread_since(&BTreeSet::new()),
            None => all_filled(&self.closing) && net_of(self.book.position()) == self.recon.booked,
        };
        if settled { Fact::No } else { Fact::Yes }
    }

    /// Whether something filled on `symbol` since it was left or last read,
    /// and nothing here would be lost by going there for its deals.
    fn fill_to_fetch(&self, symbol: &str) -> Fact {
        let Some(key) = self.key_of(symbol) else {
            return Fact::Unknown;
        };
        let Some(view) = self.left.get(&key) else {
            return Fact::No;
        };
        let asking = (self.requests.values()).any(|r| r.pending.request().is_some());
        let here = self.exit_unread(&self.config.symbol);
        if asking || self.in_flight() > 0 || here.may_be() {
            return Fact::No;
        }
        if !self.is_read() {
            return Fact::Unknown;
        }
        if view.net != view.booked && view.net != view.asked {
            return Fact::Yes;
        }
        let unread = |line: &OwnElsewhere| line.symbol == symbol && line.net_volume.is_none();
        if self.recon.elsewhere_unknown || self.recon.elsewhere.iter().any(unread) {
            Fact::Unknown
        } else {
            Fact::No
        }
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
        self.recon.proof = view.proof;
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
