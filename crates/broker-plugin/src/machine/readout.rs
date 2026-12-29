//! What is known of a symbol, the one shown or another. A chart is asked about by
//! its own symbol, and answered for the contract it trades as.
//!
//! Any line that shows something open on a contract is kept. Only a complete
//! snapshot that states nothing there takes it back.

use quantick_plugin_protocol::{OrderReport, PositionReport};
use quantick_trading::broker::{Fact, SymbolReadout};

use super::PluginCore;

impl PluginCore {
    /// What is known of `chart`. Nothing is sent from here yet, so no close is on
    /// its way and no fill waits to be booked.
    #[must_use]
    pub fn readout(&self, chart: &str) -> SymbolReadout {
        let contract = self.config.symbols.get(chart);
        SymbolReadout {
            own_open: contract.map_or(Fact::Unknown, |mapped| self.own_open(&mapped.symbol)),
            exit_unread: Fact::No,
            fill_to_fetch: Fact::No,
        }
    }

    /// Only the contract shown can be known to have nothing open.
    fn own_open(&self, contract: &str) -> Fact {
        if self.open_on.contains(contract) {
            Fact::Yes
        } else if self.symbol() == Some(contract) && self.is_position_stated() {
            Fact::No
        } else {
            Fact::Unknown
        }
    }

    /// Whether the broker stated the position shown, and nothing said since
    /// disagrees with it.
    fn is_position_stated(&self) -> bool {
        self.is_read() && !self.unknown && !self.inferred
    }

    pub(super) fn note_net(&mut self, said: &PositionReport) {
        if said.net.is_some_and(|net| !net.is_zero()) {
            self.open_on.insert(said.symbol.clone());
        }
    }

    pub(super) fn note_order(&mut self, row: &OrderReport) {
        if row.own && !row.status.is_final() {
            self.open_on.insert(row.symbol.clone());
        }
    }

    /// A complete snapshot was read.
    pub(super) fn note_flat(&mut self) {
        let flat = self.own == 0 && self.book.position().is_none();
        if flat && self.is_position_stated() {
            let shown = self.symbol().map(str::to_owned);
            self.open_on
                .retain(|contract| Some(contract) != shown.as_ref());
        }
    }
}
