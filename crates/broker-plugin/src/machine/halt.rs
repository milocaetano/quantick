//! The kill switch. It closes the contract shown and no other yet, and says so for as
//! long as it is on.

use quantick_trading::VenueEvent;
use quantick_trading::broker::{HaltedAccount, KillBridge};

use super::exit::Exit;
use super::{HALT_SHOWN_ONLY, PluginCore};

impl PluginCore {
    /// Latch it for the account named: no entry goes out until [`Self::resume`].
    /// Its flatten waits for nothing, and the exit that waited is not needed any more.
    pub fn halt(&mut self) -> Vec<VenueEvent> {
        let here = self.account.as_ref().map(|facts| HaltedAccount {
            login: facts.login,
            server: facts.server.clone(),
        });
        self.hold_halt(here.as_slice());
        self.waiting = None;
        let mut events = Vec::new();
        self.send_exit(&Exit::Flatten, &mut events);
        self.refresh_views();
        events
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
            note: self.halted.then(|| HALT_SHOWN_ONLY.to_owned()),
            ..KillBridge::default()
        }
    }
}
