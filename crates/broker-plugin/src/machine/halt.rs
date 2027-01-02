//! The kill switch: no entry leaves, and each contract of the symbol map is closed.
//!
//! A press sends one flatten for the contract shown, at once. Every other contract is
//! asked about until a snapshot says what is there, and the first one that shows a
//! position or an order of ours gets one flatten of its own. No press sends two to one
//! contract, nor any on another account. A lost link ends no press: a contract not
//! heard of yet is closed when it is, until it is acknowledged or the switch cleared. So
//! is every one, that shown too, of a press while the session ends. A press with no
//! account to send to is owed, and made once the plugin names it. A
//! halt that only stands ([`PluginCore::hold_halt`]), as one of an earlier run does, sends
//! none and holds the entries of its own accounts alone.
//!
//! A contract the plugin does not state for [`super::WAIT_MS`] is named in the reconcile
//! report, as an exit not carried out is. Acknowledging that list says that the trader
//! looked at the broker's own terminal, and counts until the contract is stated again or
//! the next press.

use std::collections::{BTreeMap, BTreeSet};

use quantick_plugin_protocol::{
    AccountName, HostToPluginMsg, OrderReport, PluginToHostMsg, PositionReport,
};
use quantick_trading::broker::{HaltedAccount, KillBridge, TradeMode};
use quantick_trading::reconcile::{Mismatch, MismatchKind};
use quantick_trading::{VenueEvent, VenueRequest};
use rust_decimal::Decimal;

use super::exit::Exit;
use super::orders::Stage;
use super::{PluginCore, SNAPSHOT_EVERY_MS, is_past, refusal, waited};

pub const HALT_MAPPED_ONLY: &str = "the kill switch closes and checks only the contracts of the plugin's symbol map - what is open on any other is not seen here, check the broker's own terminal";

pub const HALT_UNREAD: &str = "the kill switch could not read whether anything is open there - look at the broker's own terminal";

/// Short, so that the names after it fit in what a venue may say.
pub const HALT_CUT_OFF: &str = "NOT CLOSED OR READ by the kill switch before the session ended";

pub const HALT_OWED: &str = "NOTHING WAS CLOSED yet: the kill switch will still flatten once the plugin names this account - clear the switch to stop it before you close anything at the broker's own terminal";

const OWED_ELSEWHERE: &str = "NOTHING WAS CLOSED by the kill switch: it was pressed on another account than the plugin names now - press it again, or close at the broker's own terminal";

pub const OWED_UNTAKEN: &str = "NOTHING WAS CLOSED by the kill switch: no account was known when it was pressed, and no entry goes to the one named now - press it again to close there, or close at the broker's own terminal";

/// How long what a press closes may stay open before the trader is sent to the
/// terminal: until then a flatten leaves out what an earlier close may still take.
const LATE_MS: i64 = 12_000;

#[derive(Debug, Default)]
pub(super) struct Halt {
    on: bool,
    /// A press of this run, which holds whatever account is named.
    pressed_now: bool,
    /// The accounts it is for.
    accounts: Vec<HaltedAccount>,
    /// A press that had no account to send to, with the one named then, if any.
    owed: bool,
    owed_to: Option<AccountName>,
    /// Where it was pressed last, and when.
    pressed: Option<(AccountName, i64)>,
    /// The contracts this press has not closed, nor seen with nothing open.
    pub(super) left: BTreeSet<String>,
    /// The contract shown at a press made while the session ended: it had no read to
    /// wait for.
    blind: Option<String>,
    /// The contracts stated since the halt and the last lost link, and when.
    stated: BTreeMap<String, i64>,
    /// The newest answer about each since then, whatever it said.
    heard: BTreeMap<String, u64>,
    /// Snapshots asked for up to this number do not count.
    before: u64,
    asked_ms: Option<i64>,
    /// When they were asked about first.
    since: Option<i64>,
    /// Those named in the reconcile report, each with what it says, and those the
    /// trader checked himself, until they are stated.
    named: BTreeMap<String, String>,
    pub(super) checked: BTreeSet<String>,
}

impl Halt {
    pub(super) fn unread(&mut self, last_request: u64) {
        self.stated.clear();
        self.heard.clear();
        self.before = last_request;
        self.asked_ms = None;
        self.since = None;
    }
}

impl PluginCore {
    /// Latch it for the account named: no entry goes out until [`Self::resume`]. Its
    /// flatten waits for nothing, and the exit that waited is not needed any more.
    pub fn halt(&mut self) -> Vec<VenueEvent> {
        let here = self.halted_account();
        self.hold_halt(here.as_slice());
        self.halt.pressed_now = true;
        self.waiting = None;
        self.halt.unread(self.last_request);
        self.halt.checked.clear();
        self.halt.pressed = None;
        self.halt.left.clear();
        let reaches = self.account_to_close();
        self.halt.owed = reaches.is_err();
        self.halt.owed_to.clone_from(&self.named);
        if let Ok(pressed) = &reaches {
            self.halt.pressed = Some(pressed.clone());
            let shown = self.symbol().filter(|_| self.link_ends).map(str::to_owned);
            self.halt.left = self
                .mapped_elsewhere()
                .map(str::to_owned)
                .chain(shown.clone())
                .collect();
            self.halt.blind = shown;
        }
        let mut events = Vec::new();
        if self.link_ends && reaches.is_ok() {
            self.say_owed(&mut events);
        } else if reaches.is_err() {
            // Its line lasts as long as it is owed: see `owed_line`.
            self.revision = self.revision.saturating_add(1);
            events.extend(Self::blocked(HALT_OWED));
        } else if self.symbol().is_some() {
            self.send_exit(&Exit::Flatten, &mut events);
        }
        // An order known to be live elsewhere needs no answer first. A position waits for
        // the snapshot that states it: without one the plugin would only cancel its stop.
        if self.reached() {
            for contract in self.halt.left.clone() {
                self.sweep(&contract, None, false, &mut events);
            }
        }
        self.ask_elsewhere();
        self.refresh_views();
        self.warned(events)
    }

    /// Make the press that had no account to send to, once this session named one
    /// and reaches its broker.
    pub(super) fn press_owed(&mut self, events: &mut Vec<VenueEvent>) {
        let named = (self.session.as_ref()).is_some_and(|said| said.account_said);
        let can = named && self.reached() && !self.link_ends;
        if !self.halt.owed || !can || self.account_to_close().is_err() {
            return;
        }
        // A press that knew no account goes only where an entry may.
        let refused = match &self.halt.owed_to {
            Some(known) => (Some(known) != self.named.as_ref()).then_some(OWED_ELSEWHERE),
            None => self.account_block().map(|_| OWED_UNTAKEN),
        };
        if let Some(said) = refused {
            self.halt.owed = false;
            self.keep(self.place_shown(), said.to_owned(), false, true);
            events.extend(Self::blocked(said));
            return;
        }
        events.extend(self.halt());
    }

    /// The line of a press that is still owed, which no acknowledgement ends.
    pub(super) fn owed_line(&self) -> Option<Mismatch> {
        let (account, symbol) = self.place_shown();
        self.halt.owed.then(|| Mismatch {
            symbol,
            ticket: None,
            kind: MismatchKind::ExitUnsent {
                account: account.map(|account| account.login),
                said: HALT_OWED.to_owned(),
                cancels: false,
            },
        })
    }

    /// Latch it for `accounts`: a halt that stands, not a press.
    pub fn hold_halt(&mut self, accounts: &[HaltedAccount]) {
        if !std::mem::replace(&mut self.halt.on, true) {
            self.halt.unread(self.last_request);
        }
        for account in accounts {
            if !self.halt.accounts.contains(account) {
                self.halt.accounts.push(account.clone());
            }
        }
    }

    pub fn resume(&mut self) {
        let gone = std::mem::take(&mut self.halt);
        let moved = u64::from(!gone.named.is_empty() || gone.owed);
        self.revision = self.revision.saturating_add(moved);
    }

    /// Whether entries are held now. A halt that only stands holds the
    /// accounts it is for; all of them while it names none or none is known.
    #[must_use]
    pub fn halted(&self) -> bool {
        let halt = &self.halt;
        let spared = !halt.pressed_now
            && !halt.accounts.is_empty()
            && (self.halted_account())
                .is_some_and(|here| !halt.accounts.iter().any(|one| one.matches(&here)));
        halt.on && !spared
    }

    fn halted_account(&self) -> Option<HaltedAccount> {
        self.account.as_ref().map(|facts| HaltedAccount {
            login: facts.login,
            server: facts.server.clone(),
            // A plugin's halt is for both modes of one login and server.
            trade_mode: TradeMode::Unknown,
        })
    }

    /// Whether it is on for the account named.
    fn is_halted_here(&self) -> bool {
        let here = self.halted_account();
        here.is_some_and(|here| self.halt.on && self.halt.accounts.contains(&here))
    }

    /// When it was pressed on the account named, if it was.
    fn pressed_here(&self) -> Option<i64> {
        let (account, at) = self.halt.pressed.as_ref()?;
        (Some(account) == self.named.as_ref()).then_some(*at)
    }

    /// The contracts of the symbol map, without the one shown.
    fn mapped_elsewhere(&self) -> impl Iterator<Item = &str> {
        let all = self.config.symbols.values();
        all.map(|mapped| mapped.symbol.as_str())
            .filter(move |contract| Some(*contract) != self.symbol())
    }

    /// The same, and any other on which the plugin said that something is open.
    fn contracts_elsewhere(&self) -> BTreeSet<&str> {
        let known = self.open_on.keys().map(String::as_str);
        let known = known.chain(self.live_on());
        let known = known.filter(|contract| Some(*contract) != self.symbol());
        self.mapped_elsewhere().chain(known).collect()
    }

    /// Whether neither a snapshot nor the trader said what is there.
    fn is_unread(&self, contract: &str) -> bool {
        !self.halt.stated.contains_key(contract) && !self.halt.checked.contains(contract)
    }

    /// Whether `message` is a snapshot of contracts that are not shown.
    pub(super) fn answers_elsewhere(&self, message: &PluginToHostMsg) -> bool {
        let PluginToHostMsg::ExecSnapshot {
            symbol, position, ..
        } = message
        else {
            return false;
        };
        let elsewhere = self.contracts_elsewhere();
        let mut said = [symbol, &position.symbol].into_iter();
        said.all(|said| elsewhere.contains(said.as_str()))
    }

    /// Name the contracts elsewhere that were asked about and not stated for too long,
    /// and at which no exit may still be answered. One outside the map is named at once:
    /// no chart can go there, and no flatten does.
    fn name_unread(&mut self) {
        let silent = |contract: &&str| {
            let stated = self.halt.stated.get(*contract).copied();
            let last = stated.or(self.halt.since).zip(self.clock);
            let late = last.is_some_and(|(at, now_ms)| waited(at, now_ms));
            let mapped = self.mapped_elsewhere().any(|on| on == *contract);
            let mut exits = self.exits_at(contract);
            (late || !mapped)
                && (self.is_unread(contract) || self.may_be_open(contract))
                && !exits.any(|exit| self.awaits_answer(exit))
        };
        let named: BTreeMap<String, String> = if self.is_halted_here() {
            let silent = self.contracts_elsewhere().into_iter().filter(silent);
            silent
                .map(|contract| (contract.to_owned(), self.unread_line(contract)))
                .collect()
        } else {
            BTreeMap::new()
        };
        if named != self.halt.named {
            self.halt.named = named;
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// The trader answers for all that is known there, so the line names it: news of it
    /// is another line, and another revision.
    fn unread_line(&self, contract: &str) -> String {
        let mut line = HALT_UNREAD.to_owned();
        let last = self.open_on.get(contract).filter(|net| !net.is_zero());
        if let Some(net) = last {
            line = format!("{line}; the plugin last said that {net} is open");
        }
        for one in self.shown_at(contract) {
            let live = match one.stage() {
                Stage::Queued | Stage::Working => "the plugin last said that it is live",
                _ => "may still be live",
            };
            line = format!(
                "{line}; {}: {live}, {} filled",
                one.tag(),
                one.said_filled()
            );
        }
        if self.open_on.contains_key(contract) && line == HALT_UNREAD {
            line = format!("{line}; an order there may have traded");
        }
        line
    }

    pub(super) fn unread_by_the_switch(&self) -> impl Iterator<Item = Mismatch> {
        self.halt.named.iter().map(|(contract, said)| Mismatch {
            symbol: contract.clone(),
            ticket: None,
            kind: MismatchKind::ExitUnsent {
                account: self.account.as_ref().map(|facts| facts.login),
                said: said.clone(),
                cancels: false,
            },
        })
    }

    /// The trader looked at the broker's own terminal: nothing is open at those named,
    /// and none of the orders named is live. What is heard later still says otherwise.
    pub(super) fn check_named(&mut self) {
        for contract in std::mem::take(&mut self.halt.named).into_keys() {
            let live = self.ids(|one| one.stage().is_shown() && self.is_at(one, &contract));
            for id in live {
                self.move_to(id, Stage::Acknowledged, &mut Vec::new());
            }
            self.open_on.remove(&contract);
            self.unnetted.remove(&contract);
            // It is asked about still. What opens there later is not of this press.
            self.halt.stated.remove(&contract);
            self.halt.left.remove(&contract);
            self.halt.checked.insert(contract);
        }
    }

    /// While it is on, ask about each contract elsewhere that was not seen with nothing
    /// open, every [`SNAPSHOT_EVERY_MS`].
    pub(super) fn ask_elsewhere(&mut self) {
        self.name_unread();
        let Some(now_ms) = self
            .clock
            .filter(|_| self.is_halted_here() && self.reached())
        else {
            return;
        };
        if (self.halt.asked_ms).is_some_and(|at| !is_past(at, SNAPSHOT_EVERY_MS, now_ms)) {
            return;
        }
        let unclear = self
            .contracts_elsewhere()
            .into_iter()
            .filter(|on| !self.halt.stated.contains_key(*on) || self.may_be_open(on));
        let unclear: BTreeSet<String> = unclear.map(str::to_owned).collect();
        self.halt.asked_ms = Some(now_ms);
        self.halt.since.get_or_insert(now_ms);
        for symbol in unclear {
            let request = self.take_request(now_ms);
            self.push(HostToPluginMsg::ExecSnapshotRequest { request, symbol });
        }
    }

    /// A snapshot of a contract that is not shown. Only a complete one with a position
    /// says what is there, and none older than the last answer.
    pub(super) fn on_snapshot_elsewhere(
        &mut self,
        request: u64,
        rows: &[OrderReport],
        position: &PositionReport,
        complete: bool,
        events: &mut Vec<VenueEvent>,
    ) {
        let symbol = position.symbol.as_str();
        let last = self.halt.heard.get(symbol).copied();
        if !self.is_halted_here() || request <= last.unwrap_or(self.halt.before) {
            return;
        }
        self.halt.heard.insert(symbol.to_owned(), request);
        self.on_rows(complete.then_some(request), rows, position, events);
        self.note_over();
        let net = position.net.filter(|_| complete);
        if let Some(net) = net.filter(|_| !position.inferred) {
            self.finish_exits(symbol, request, net, events);
        }
        let stated = net.is_some() && !position.inferred;
        let open = self.sweep(symbol, position.net, stated, events);
        if let (Some(_), Some(now_ms)) = (net, self.clock)
            && (open || stated)
        {
            self.halt.stated.insert(symbol.to_owned(), now_ms);
            self.halt.checked.remove(symbol);
            if !open {
                self.open_on.remove(symbol);
            }
        }
    }

    /// Whether the last press has contracts left, on the account named.
    pub(super) fn owes_a_flatten(&self) -> bool {
        self.pressed_here().is_some() && !self.halt.left.is_empty()
    }

    /// The session ends before the switch closed or read every contract.
    pub(super) fn say_owed(&self, events: &mut Vec<VenueEvent>) {
        if self.owes_a_flatten() {
            let left: Vec<&str> = self.halt.left.iter().map(String::as_str).collect();
            let said = format!("{HALT_CUT_OFF}: {}", left.join(", "));
            events.push(refusal(None, Some(&said), VenueRequest::Close));
        }
    }

    /// Send what the last press still owes `symbol`, if `net` or an order of ours is
    /// open there; it owes nothing once the broker `stated` that nothing is. The contract
    /// shown at a press that had to wait, and shown still, gets it blind where no net is
    /// known, as a press does. Answers whether something is open.
    pub(super) fn sweep(
        &mut self,
        symbol: &str,
        net: Option<Decimal>,
        stated: bool,
        events: &mut Vec<VenueEvent>,
    ) -> bool {
        let known = net.unwrap_or(Decimal::ZERO);
        let open = !known.is_zero() || self.shown_at(symbol).next().is_some();
        if self.link_ends || self.pressed_here().is_none() || !self.halt.left.contains(symbol) {
            return open;
        }
        let blind = self.halt.blind.as_deref() == Some(symbol) && self.symbol() == Some(symbol);
        if net.is_none() && blind {
            self.send_exit(&Exit::Flatten, events);
            return true;
        }
        // Nothing is said of a flatten that left: its answer and its row do that.
        let sent = if open {
            self.send_flatten(symbol.to_owned(), known)
        } else {
            Ok(())
        };
        match sent {
            Ok(()) if open || stated => {
                self.halt.left.remove(symbol);
            }
            Ok(()) => {}
            Err(sentence) => events.extend(Self::blocked(sentence)),
        }
        open
    }

    /// The core holds the latch in memory alone: whoever keeps it over a
    /// restart says so in `durable`.
    #[must_use]
    pub fn kill_bridge(&self) -> KillBridge {
        let held_here = self.is_halted_here();
        let elsewhere = self.contracts_elsewhere();
        let open_elsewhere = elsewhere.iter().any(|on| self.may_be_open(on));
        let closing = self.pressed_here().zip(self.clock);
        let in_time = closing.is_some_and(|(at, now_ms)| !is_past(at, LATE_MS, now_ms));
        KillBridge {
            halted: self.halt.on,
            durable: self.halt.on.then_some(false),
            own_elsewhere_unknown: !self.halt.named.is_empty()
                || elsewhere.iter().any(|on| self.is_unread(on)),
            open_elsewhere,
            accounts: self.halt.accounts.clone(),
            held_here,
            // A halt that only stands closes nothing, so nothing of it is late.
            late: held_here
                && self.halt.pressed_now
                && !in_time
                && (open_elsewhere || !self.is_flat()),
            note: self.halt.on.then(|| HALT_MAPPED_ONLY.to_owned()),
            ..KillBridge::default()
        }
    }
}
