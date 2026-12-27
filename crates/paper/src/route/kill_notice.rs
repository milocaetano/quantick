//! What the window says for as long as the kill switch is on: orders are
//! blocked, for which account, and what is still open there.
//!
//! It only reads. A window paints these words; nothing here is refused, sent
//! or cleared. Flat is said only of what was read: a broker that is away, that
//! has not confirmed the halt or that disagrees with the book is never flat.

use quantick_trading::broker::HaltedAccount;
use quantick_trading::reconcile::MismatchKind;
use quantick_trading::{BrokerVenue, LinkState};

use super::Route;
use crate::PaperAccount;

/// What is open where the kill switch is on, the state to act on last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum KillState {
    Flat,
    Closing,
    /// The broker's bridge has not said that it took the halt.
    NotConfirmed,
    /// The broker account logged in is not the one it was pressed for.
    OtherAccount,
    NotKnown,
}

impl KillState {
    /// The state in a word or two, for the toolbar.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Closing => "closing",
            Self::NotConfirmed => "waiting",
            Self::OtherAccount => "elsewhere",
            Self::NotKnown => "not known",
        }
    }

    /// The same where there is room, for the status line.
    const fn words(self) -> &'static str {
        match self {
            Self::NotConfirmed => "not confirmed by the broker",
            Self::OtherAccount => "for another broker account",
            Self::NotKnown => "what is open is not known",
            Self::Flat | Self::Closing => self.word(),
        }
    }
}

/// The words while the kill switch is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillNotice {
    pub state: KillState,
    /// The status line: `kill switch on · orders blocked · flat`.
    pub status: String,
    /// The whole of it: `Kill switch on: orders are blocked. Simulated is flat.`
    pub sentence: String,
}

impl KillNotice {
    /// The notice on the chart of `view`; `None` while the kill switch is off.
    /// `tripped` holds every simulator; `venue` may be latched on its own.
    pub(super) fn read(
        tripped: bool,
        offered: bool,
        venue: Option<&dyn BrokerVenue>,
        view: &PaperAccount,
        charts: &[&PaperAccount],
    ) -> Option<Self> {
        let latched = venue.is_some_and(|venue| venue.halted());
        if !tripped && !latched {
            return None;
        }
        let on_broker = view.broker_shown();
        let facts = venue.and_then(BrokerVenue::account);
        let name = facts.map_or_else(
            || "broker account".to_owned(),
            |facts| format!("{} account", Route::of_mode(facts.trade_mode).word()),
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
            parts.push(broker_part(venue, &name));
        }
        let state = parts.iter().map(|(state, _)| *state).max()?;
        // Released on the simulators, still held at the broker.
        let (status, lead) = if tripped || on_broker {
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
        let words = parts.into_iter().map(|(_, words)| words);
        Some(Self {
            state,
            status: format!("{status} · {}", state.words()),
            sentence: std::iter::once(lead)
                .chain(words)
                .collect::<Vec<_>>()
                .join(" "),
        })
    }
}

/// What is open at the broker, and whether the halt is for the account
/// logged in.
fn broker_part(venue: Option<&dyn BrokerVenue>, name: &str) -> (KillState, String) {
    let not_known = |why: &str| (KillState::NotKnown, why.to_owned());
    let Some(venue) = venue.filter(|venue| venue.link_state() == LinkState::Up) else {
        return not_known("There is no link with the broker: what is open there is not known.");
    };
    let Some(facts) = venue.account() else {
        return not_known("The terminal names no account: what is open there is not known.");
    };
    let kill = venue.kill_bridge();
    let here = HaltedAccount {
        login: facts.login,
        server: facts.server.clone(),
    };
    if kill.accounts.is_empty() {
        return not_known("The broker account it is for is not known.");
    }
    if !kill.accounts.contains(&here) {
        return (
            KillState::OtherAccount,
            format!("At the broker it is for another account, not the {name} logged in."),
        );
    }
    if !kill.confirmed {
        return (
            KillState::NotConfirmed,
            format!("The {name} has not confirmed it yet: check the terminal."),
        );
    }
    let report = venue.reconcile();
    let elsewhere = |kind: &MismatchKind| matches!(kind, MismatchKind::ExposureElsewhere(_));
    let (other_symbols, disagrees) = (
        report.mismatches.iter().any(|m| elsewhere(&m.kind)),
        report.mismatches.iter().any(|m| !elsewhere(&m.kind)),
    );
    let unread = !venue.is_read() || venue.position_unknown() || report.account_unread;
    let (state, mut words) = if unread || kill.own_elsewhere_unknown || disagrees {
        not_known(&format!(
            "What is open on the {name} is not known: check the terminal."
        ))
    } else if !venue.is_idle() || other_symbols {
        (
            KillState::Closing,
            format!("Positions and orders on the {name} are being closed."),
        )
    } else if venue.foreign_counts() == (0, 0) {
        (KillState::Flat, format!("The {name} is flat."))
    } else {
        // The sweep leaves what other robots and the trader's hand opened.
        let words = format!("Quantick has nothing open on the {name}.");
        (KillState::Flat, words)
    };
    if kill.accounts.len() > 1 {
        words.push_str(" It is on for another account too.");
    }
    (state, words)
}
