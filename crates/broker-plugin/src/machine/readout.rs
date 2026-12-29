//! What is known of a symbol, the one shown or another. A chart is asked about by
//! its own symbol, and answered for the contract it trades as.
//!
//! Any line that shows something open on a contract is kept. Only a complete
//! snapshot that states nothing there takes it back.

use quantick_plugin_protocol::{OrderReport, PositionReport};
use quantick_trading::broker::{Fact, SymbolReadout};

use super::PluginCore;
use super::orders::tag_of;

impl PluginCore {
    /// What is known of `chart`. An order left on another contract may have filled
    /// there with nobody saying so.
    #[must_use]
    pub fn readout(&self, chart: &str) -> SymbolReadout {
        let contract = (self.config.symbols.get(chart)).map(|mapped| mapped.symbol.as_str());
        let filled = contract.is_some_and(|contract| self.filled_away.contains(contract));
        let unread = contract.is_some_and(|contract| self.is_exit_unread(contract));
        let waits = self.exit_waits() && contract == self.symbol();
        SymbolReadout {
            own_open: contract.map_or(Fact::Unknown, |contract| self.own_open(contract)),
            exit_unread: if filled || unread || waits {
                Fact::Yes
            } else {
                Fact::No
            },
            fill_to_fetch: if contract.is_none() || contract == self.symbol() {
                Fact::No
            } else if filled && self.closes_in_flight() == 0 {
                Fact::Yes
            } else {
                Fact::Unknown
            },
        }
    }

    /// Only the contract shown can be known to have nothing open.
    fn own_open(&self, contract: &str) -> Fact {
        if self.symbol() == Some(contract) && self.is_position_stated() {
            if self.is_flat() { Fact::No } else { Fact::Yes }
        } else if self.open_on.contains(contract) {
            Fact::Yes
        } else {
            Fact::Unknown
        }
    }

    /// Whether the broker stated the position shown, and nothing said since
    /// disagrees with it.
    fn is_position_stated(&self) -> bool {
        self.is_read() && !self.unknown && !self.inferred
    }

    /// No position and no order that may still trade.
    pub(super) fn is_flat(&self) -> bool {
        self.book.position().is_none() && self.shown().next().is_none()
    }

    pub(super) fn note_net(&mut self, said: &PositionReport) {
        if said.net.is_some_and(|net| !net.is_zero()) {
            self.open_on.insert(said.symbol.clone());
        }
    }

    pub(super) fn note_order(&mut self, row: &OrderReport) {
        if tag_of(row).is_some() && !row.status.is_final() {
            self.open_on.insert(row.symbol.clone());
        }
    }

    /// After a complete snapshot, and before the contract shown is left.
    pub(super) fn note_flat(&mut self) {
        if self.is_flat() && self.is_position_stated() {
            let shown = self.symbol().map(str::to_owned);
            self.open_on
                .retain(|contract| Some(contract) != shown.as_ref());
        }
    }
}
