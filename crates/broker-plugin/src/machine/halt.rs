//! The kill switch. It closes nothing yet, and says so for as long as it is on.

use quantick_trading::VenueEvent;
use quantick_trading::broker::{HaltedAccount, KillBridge};

use super::{HALT_CLOSED_NOTHING, PluginCore};

impl PluginCore {
    /// Latch it for the account named: no entry goes out until [`Self::resume`].
    /// What is open stays open, and that is said.
    pub fn halt(&mut self) -> Vec<VenueEvent> {
        let here = self.account.as_ref().map(|facts| HaltedAccount {
            login: facts.login,
            server: facts.server.clone(),
        });
        self.hold_halt(here.as_slice());
        Self::blocked(HALT_CLOSED_NOTHING)
    }

    /// Latch it for `accounts`: a halt that stands, not a press.
    pub fn hold_halt(&mut self, accounts: &[HaltedAccount]) {
        self.halted = true;
        for account in accounts {
            if !self.halted_on.contains(account) {
                self.halted_on.push(account.clone());
            }
        }
    }

    pub fn resume(&mut self) {
        self.halted = false;
        self.halted_on.clear();
    }

    #[must_use]
    pub fn halted(&self) -> bool {
        self.halted
    }

    /// Nothing outside this process holds the latch: a restart forgets it. A plugin
    /// never lists what is open on every contract, only on those it was asked about.
    #[must_use]
    pub fn kill_bridge(&self) -> KillBridge {
        KillBridge {
            halted: self.halted,
            durable: self.halted.then_some(false),
            own_elsewhere_unknown: true,
            open_elsewhere: (self.open_on.iter())
                .any(|contract| Some(contract.as_str()) != self.symbol()),
            accounts: self.halted_on.clone(),
            note: self.halted.then(|| HALT_CLOSED_NOTHING.to_owned()),
            ..KillBridge::default()
        }
    }
}
