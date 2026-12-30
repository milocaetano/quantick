//! Which account the kill switch is for: the one on screen when it was
//! pressed. On any other the bridge sends nothing, so exits there do not wait
//! for its sweep, and the trader is told whose halt it is.
//!
//! An older bridge sweeps whatever account is logged in. It is asked to halt
//! only once a state shows an account the halt is for.

use quantick_trading::broker::HaltedAccount;
use quantick_trading::{AccountFacts, TradeMode, VenueEvent};

use super::{BrokerCore, LinkState, Pending};
use crate::account::facts_from_line;
use crate::wire::{AccountName, Request, State};

/// How long the bridge's sweep may take before the trader is sent to the
/// terminal: its longest wait between two closes (`UNSEEN_REST_S` in
/// `bridge/mt5/quantick_bridge_kill.py`).
const SWEEP_LATE_MS: i64 = 12_000;

pub(super) fn name_of(facts: &AccountFacts) -> AccountName {
    let trade_mode = match facts.trade_mode {
        TradeMode::Demo => "demo",
        TradeMode::Contest => "contest",
        TradeMode::Real => "real",
        TradeMode::Unknown => "",
    };
    AccountName {
        login: facts.login,
        server: facts.server.clone(),
        trade_mode: trade_mode.to_owned(),
        held: false,
    }
}

/// Whether `accounts` names `here`.
fn names(accounts: &[AccountName], here: &AccountName) -> bool {
    accounts.iter().any(|account| account.matches(here))
}

impl BrokerCore {
    pub(super) fn halt_covers(&mut self, account: AccountName) {
        if !self.kill.accounts.contains(&account) {
            self.kill.accounts.push(account);
        }
    }

    /// The accounts the halt is for, by login and server, as the port names them.
    pub(super) fn halted_accounts(&self) -> Vec<HaltedAccount> {
        let mut accounts = Vec::new();
        for name in &self.kill.accounts {
            let account = HaltedAccount {
                login: name.login,
                server: name.server.clone(),
            };
            if !accounts.contains(&account) {
                accounts.push(account);
            }
        }
        accounts
    }

    /// Whether the halt is for the account logged in.
    fn halted_here(&self) -> bool {
        let here = self.account.as_ref().map(name_of);
        here.is_some_and(|here| names(&self.kill.accounts, &here))
    }

    /// Whether the bridge's sweep closes on the account logged in.
    pub(super) fn sweeps_here(&self) -> bool {
        let any = self.kill.bridge && !self.kill.by_account;
        self.kill.latched && (any || self.halted_here())
    }

    /// Latch for `accounts` and those the bridge names: a halt that stands,
    /// not a press.
    pub fn hold_halt(&mut self, accounts: &[HaltedAccount]) -> Vec<VenueEvent> {
        self.kill.latched = true;
        for account in accounts {
            // The port names no mode: until the bridge says one, it is for both
            // of one login and server.
            self.halt_covers(AccountName {
                login: account.login,
                server: account.server.clone(),
                trade_mode: String::new(),
                held: true,
            });
        }
        if self.link == LinkState::Up {
            self.ask_halt_again();
        }
        Vec::new()
    }

    /// Ask the bridge to halt: on a halt and on every return of the link, as a bridge
    /// that missed it holds no latch. A repeated halt is the fail-safe side: at worst
    /// the bridge sweeps again.
    pub(super) fn ask_halt_again(&mut self) {
        if self.kill.by_account || (self.has_state && self.halted_here()) {
            self.ask_halt();
        }
    }

    /// Not once a resume is answered.
    fn ask_halt(&mut self) {
        if self.kill.latched && self.kill.resume_answered.is_none() && !self.incompatible {
            let accounts = self.kill.accounts.clone();
            self.queue(Pending::Halt, &Request::Halt { accounts });
        }
    }

    /// The latch as `state` says it, and the halt asked for if the bridge does
    /// not hold it for the account logged in.
    pub(super) fn kill_on_state(&mut self, state: &State) {
        self.kill.bridge = state.halted;
        self.kill.held_here = false;
        if state.halted {
            self.kill.latched = true;
            let pair = |of: &AccountName| (of.login, of.server.clone());
            let moded: Vec<_> = (state.halted_on.iter())
                .filter(|account| !account.trade_mode.is_empty())
                .map(pair)
                .collect();
            (self.kill.accounts).retain(|account| !account.held || !moded.contains(&pair(account)));
            for account in &state.halted_on {
                self.halt_covers(account.clone());
            }
        } else if self.kill.resume_answered.take().is_some() {
            self.kill.latched = false;
            self.kill.first_login = false;
            self.kill.accounts.clear();
        }
        let Some(line) = &state.account else { return };
        let mut facts = facts_from_line(line);
        self.modes.keep(&mut facts);
        let here = name_of(&facts);
        if std::mem::take(&mut self.kill.first_login) {
            self.halt_covers(here.clone());
        }
        let held = state.halted && (!self.kill.by_account || names(&state.halted_on, &here));
        self.kill.held_here = held;
        let asked = (self.requests.values()).any(|r| matches!(r.pending, Pending::Halt));
        if !held && !asked && names(&self.kill.accounts, &here) {
            self.ask_halt();
        }
    }

    /// Whether own positions or orders are open on other symbols.
    pub(super) fn open_elsewhere(&self) -> bool {
        (self.recon.elsewhere.iter()).any(|line| line.positions > 0 || line.orders > 0)
    }

    /// At each told time: whether what the sweep closes is still open.
    /// Counted for one account; a state that names none leaves the count.
    pub(super) fn note_unclosed(&mut self, now_ms: i64) {
        let Some(here) = self.account.as_ref().map(name_of) else {
            return;
        };
        let open = self.may_be_open() || !self.working.is_empty() || self.open_elsewhere();
        let left = open && self.kill.bridge && self.sweeps_here();
        let counted = self.kill.open_since.take().filter(|(of, _)| *of == here);
        let since = counted.map_or(now_ms, |(_, since)| since);
        self.kill.open_since = left.then_some((here, since));
    }

    /// Whether what the sweep closes on the account logged in should be closed
    /// by now and is not.
    pub(super) fn sweep_late(&self) -> bool {
        let here = self.account.as_ref().map(name_of);
        (self.kill.open_since.as_ref().zip(self.silence.clock)).is_some_and(|((of, since), now)| {
            Some(of) == here.as_ref() && now.saturating_sub(*since) >= SWEEP_LATE_MS
        })
    }

    /// What to say while the halt is for another account, or for none known,
    /// or what it closes stays open.
    pub(super) fn halt_note(&self) -> Option<String> {
        let here = self.account.as_ref().map(name_of);
        let others: Vec<String> = (self.kill.accounts.iter())
            .filter(|account| !here.as_ref().is_some_and(|here| account.matches(here)))
            .map(|account| account.text(here.as_ref()))
            .collect();
        if !self.kill.latched {
            return None;
        }
        let late = (self.sweep_late())
            .then_some(" Something on this account is not closed yet, check the terminal.");
        if others.is_empty() && self.halted_here() {
            return late.map(|late| format!("The kill switch is on.{late}"));
        }
        let late = late.unwrap_or_default();
        let first = "the first account that logs in, as none was seen yet";
        let named = format!(
            "{}, not confirmed flat. Clearing it clears it for every account",
            others.join(" and ")
        );
        let whose = match (self.kill.first_login, others.is_empty()) {
            (true, true) => first.to_owned(),
            (true, false) => format!("{first}, and for {named}"),
            (false, true) => {
                "an account that is not known. Press it again on the account to close, or clear it"
                    .to_owned()
            }
            (false, false) => named,
        };
        let closes = match (
            self.kill.bridge && !self.kill.by_account,
            self.halted_here(),
        ) {
            (true, _) => "This older bridge closes on any account logged in: update it.",
            (false, true) => "It is for this account too.",
            (false, false) => "It closes nothing on this account.",
        };
        Some(format!(
            "The kill switch is on for {whose}. Entries are refused. {closes}{late}"
        ))
    }
}
