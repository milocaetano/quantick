//! What the window says for as long as the kill switch is on, and for the
//! rest of the day it tripped on: orders are blocked, for which account, and
//! what is still open there.
//!
//! It only reads. A window paints these words, and the row that clears the
//! switch; nothing here is sent or cleared. Closed is said only of what was
//! read: not of a broker that is away, that has not confirmed the halt or that
//! disagrees with the book.

use quantick_trading::broker::HaltedAccount;
use quantick_trading::reconcile::MismatchKind;
use quantick_trading::{BrokerVenue, LinkState};

use super::AccountRow;
use super::clear_hold::{self, NO_ACCOUNT, OPEN_HERE};
use crate::PaperAccount;

/// What is open where the kill switch is on, the state to act on last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum KillState {
    /// Off again, by a clear or a restart, but the day it tripped on stays
    /// locked.
    Today,
    /// The simulator, which holds nothing.
    Flat,
    /// Nothing of quantick's own is open at the broker.
    NothingOpen,
    /// Something is, under a halt of an earlier run, which closes nothing.
    LeftOpen,
    Closing,
    /// The broker's bridge has not said that it took the halt.
    NotConfirmed,
    /// The broker account logged in is not the one it was pressed for.
    OtherAccount,
    NotKnown,
    /// The closes should have filled by now and did not.
    NotClosed,
}

impl KillState {
    /// The state in a word or two, for the toolbar.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Flat => "flat",
            Self::NothingOpen => "on",
            Self::LeftOpen => "open",
            Self::Closing => "closing",
            Self::NotConfirmed => "waiting",
            Self::OtherAccount => "elsewhere",
            Self::NotKnown => "not known",
            Self::NotClosed => "not closed",
        }
    }

    /// The least the status line says, where there is no room.
    #[must_use]
    pub const fn short(self) -> &'static str {
        match self {
            Self::Today => "kill switch today",
            _ => "kill switch on",
        }
    }

    /// The same where there is room, for the status line.
    const fn words(self) -> &'static str {
        match self {
            Self::Today => "no entries until tomorrow",
            Self::NothingOpen => "quantick has nothing open",
            Self::LeftOpen => "open, and nothing is closing it",
            Self::NotConfirmed => "not confirmed by the broker",
            Self::OtherAccount => "for another broker account",
            Self::NotKnown => "what is open is not known",
            Self::NotClosed => "not closed yet, check the terminal",
            Self::Flat | Self::Closing => self.word(),
        }
    }
}

/// The words while the kill switch is on, and for the rest of the day it tripped on.
#[derive(Debug, Clone, PartialEq)]
pub struct KillNotice {
    pub state: KillState,
    /// The status line: `kill switch on · orders blocked · flat`.
    pub status: String,
    /// The whole of it: `Kill switch on: orders are blocked. Simulated is flat.`
    pub sentence: String,
    /// The row held to clear it, or why it may not be; none once it is off.
    pub row: Option<AccountRow>,
}

impl KillNotice {
    /// Off, on a day it tripped on: the day lock refuses every entry.
    pub(super) fn today() -> Self {
        let state = KillState::Today;
        Self {
            state,
            status: format!("kill switch tripped today · {}", state.words()),
            sentence: format!("The kill switch was tripped today: {}.", state.words()),
            row: None,
        }
    }

    /// The notice on the chart of `view`; `None` while the kill switch is off.
    /// `tripped` holds every simulator; `venue` may be latched on its own.
    pub(super) fn read(
        tripped: bool,
        offered: bool,
        venue: Option<&dyn BrokerVenue>,
        view: &PaperAccount,
        charts: &[&PaperAccount],
        restored: bool,
    ) -> Option<Self> {
        let latched = venue.is_some_and(|venue| venue.halted());
        if !tripped && !latched {
            return None;
        }
        let on_broker = view.broker_shown();
        let facts = venue.and_then(BrokerVenue::account);
        let name = facts.map_or_else(
            || "broker account".to_owned(),
            |facts| format!("{} account", crate::route::of_mode(facts.trade_mode).word()),
        );
        let mut parts = Vec::new();
        let sims_open = charts.iter().any(|chart| !chart.sim_idle());
        // On a broker chart the simulator is named only while it is not done.
        if tripped && (sims_open || !on_broker) {
            parts.push(if sims_open {
                let words = "Simulated positions close at the next trade.";
                (KillState::Closing, words.to_owned())
            } else {
                (KillState::Flat, "Simulated is flat.".to_owned())
            });
        }
        if offered || venue.is_some() {
            parts.push(broker_part(venue, &name, restored));
        }
        let state = parts.iter().map(|(state, _)| *state).max()?;
        // A halt of an earlier run holds no other account than its own.
        let spared = state == KillState::OtherAccount && venue.is_some() && !latched;
        // Released on the simulators, still held at the broker.
        let (status, lead) = if spared && on_broker {
            (
                "kill switch on for another account".to_owned(),
                format!("Kill switch on for another broker account: orders on the {name} go."),
            )
        } else if tripped || on_broker {
            (
                "kill switch on · orders blocked".to_owned(),
                "Kill switch on: orders are blocked.".to_owned(),
            )
        } else {
            (
                format!("kill switch on for the {name}"),
                format!("Kill switch on for the {name}: orders there are blocked."),
            )
        };
        let kill = venue.map(BrokerVenue::kill_bridge).unwrap_or_default();
        // A halt of an earlier run may be another plugin's account, which no
        // login here reaches: the trader may still clear it.
        let anothers = restored && state == KillState::OtherAccount;
        let refused = clear_hold::refusal(state, venue, sims_open).filter(|_| !anothers);
        let mut row = clear_hold::row(refused);
        if anothers {
            let logins: Vec<String> = kill
                .accounts
                .iter()
                .map(|one| one.login.to_string())
                .collect();
            row.subs.push(format!(
                "It is for account {}: check it at its broker first, clearing here ends its kill switch.",
                logins.join(", ")
            ));
        }
        let for_nobody = kill.accounts.is_empty() && !kill.held_here;
        if row.subs == [clear_hold::NOT_KNOWN] && facts.is_some() && for_nobody {
            row.subs.push(NO_ACCOUNT.to_owned());
        }
        if state == KillState::OtherAccount && venue.is_some_and(clear_hold::open_there) {
            row.subs.push(OPEN_HERE.to_owned());
        }
        let words = parts.into_iter().map(|(_, words)| words);
        Some(Self {
            state,
            status: format!("{status} · {}", state.words()),
            sentence: std::iter::once(lead)
                .chain(words)
                .collect::<Vec<_>>()
                .join(" "),
            row: Some(row),
        })
    }
}

/// What is open at the broker, and whether the halt is for the account
/// logged in. Only quantick's own is read on every symbol, so only that is
/// called closed: another robot's or the trader's own hand may hold more.
fn broker_part(venue: Option<&dyn BrokerVenue>, name: &str, restored: bool) -> (KillState, String) {
    let not_known = |why: &str| (KillState::NotKnown, why.to_owned());
    let Some(venue) = venue.filter(|venue| venue.link_state() == LinkState::Up) else {
        return not_known(
            "No link with the broker, what is open there is not known: check the terminal.",
        );
    };
    let Some(facts) = venue.account() else {
        return not_known("No broker account can be read: what is open there is not known.");
    };
    let kill = venue.kill_bridge();
    let here = HaltedAccount::of(facts);
    if !kill.held_here {
        if kill.accounts.is_empty() {
            return not_known("The broker account it is for is not known.");
        }
        if !kill.accounts.iter().any(|account| account.matches(&here)) {
            return (
                KillState::OtherAccount,
                format!("At the broker it is for another account, not the {name} logged in."),
            );
        }
        return (
            KillState::NotConfirmed,
            format!("The {name} has not confirmed it yet: check the terminal."),
        );
    }
    let report = venue.reconcile();
    // An exit that was refused before says nothing of what is open now.
    let known = |kind: &MismatchKind| {
        matches!(
            kind,
            MismatchKind::ExposureElsewhere(_) | MismatchKind::ExitUnsent { .. }
        )
    };
    let disagrees = report.mismatches.iter().any(|m| !known(&m.kind));
    let unread = !venue.is_read() || venue.position_unknown() || report.account_unread;
    let open = !venue.is_idle() || kill.open_elsewhere;
    let unknown = unread || kill.own_elsewhere_unknown || disagrees || (report.paused && !open);
    let (state, mut words) = if unknown {
        not_known(&format!(
            "What is open on the {name} is not known: check the terminal."
        ))
    } else if open && restored {
        (
            KillState::LeftOpen,
            format!(
                "Something on the {name} is open and nothing is closing it: close it yourself."
            ),
        )
    } else if kill.late {
        (
            KillState::NotClosed,
            format!("Something on the {name} is still not closed: check the terminal."),
        )
    } else if open {
        (
            KillState::Closing,
            format!("Positions and orders on the {name} are being closed."),
        )
    } else {
        (
            KillState::NothingOpen,
            format!("Quantick has nothing open on the {name}."),
        )
    };
    if !kill.accounts.iter().all(|account| account.matches(&here)) {
        words.push_str(" It is on for another account too.");
    }
    (state, words)
}
