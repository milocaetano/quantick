//! Whether the deals show how the listed position came about. An empty list
//! proves nothing: a terminal that is connecting, just logged in or slow may
//! answer with one while a position is open. A position is proven gone only
//! once the deals took off all that was listed.

use rust_decimal::Decimal;

/// How many lists in a row, with no deal between them, make a position the
/// trader accepted the one to go on from: a deal may come some states late, and
/// would count twice after an earlier start.
const SETTLED: u8 = 5;

/// The own net position by its deals alone, bought positive.
#[derive(Debug, Clone, Default)]
pub(super) struct Proof {
    /// Each net the deals made since they last agreed with a list, that one first.
    /// Empty until a position was listed or seen to open: a first list of
    /// nothing may be wrong.
    passed: Vec<Decimal>,
    /// The last position listed, while no deal explains it.
    unexplained: Option<Decimal>,
    /// The trader accepted a position in place of what the deals say: the book
    /// may be off by a deal yet to come, and a list like it shows nothing new.
    accepted: bool,
    /// The deals do explain the accepted position: an older list, or their last
    /// one came late.
    explained: bool,
    /// How many lists in a row agreed with the book, since the last deal.
    steady: u8,
}

impl Proof {
    /// The first list of an account, with `net` open.
    pub(super) fn first(net: Decimal) -> Self {
        let mut proof = Self::default();
        if !net.is_zero() {
            proof.start(net);
        }
        proof
    }

    /// Go on from `net`, which was listed.
    pub(super) fn start(&mut self, net: Decimal) {
        *self = Self {
            passed: vec![net],
            ..Self::default()
        };
    }

    /// The trader accepts `shown` in place of what the book has. That is no
    /// proof: its deals may be on their way, or read already with the list
    /// behind them.
    pub(super) fn accept(&mut self, shown: Decimal) {
        if self.holds(shown) {
            self.start(shown);
        } else if !shown.is_zero() {
            (self.accepted, self.steady) = (true, 0);
            self.explained = self.unexplained.is_none();
        }
    }

    /// The next deal opens a position: nothing was open before it.
    pub(super) fn opens(&mut self) {
        if self.passed.is_empty() && self.unexplained.is_none() {
            self.start(Decimal::ZERO);
        }
    }

    pub(super) fn deal(&mut self, signed: Decimal) {
        self.steady = 0;
        let Some(last) = self.passed.last() else {
            return;
        };
        let net = *last + signed;
        self.passed.push(net);
        if (self.unexplained.take_if(|listed| *listed == net)).is_some() {
            self.explained = self.accepted;
        }
    }

    /// The terminal lists `shown`; the book has `booked`, which an
    /// acknowledgement of the trader may have moved. A list may be older than
    /// the deals read with it, so any net they passed explains it.
    pub(super) fn listed(&mut self, shown: Decimal, booked: Decimal) {
        let (open, agrees) = (!shown.is_zero(), shown == booked);
        self.steady = if open && agrees {
            self.steady.saturating_add(1)
        } else {
            0
        };
        let passed = self.passed.contains(&shown);
        let last = self.passed.last() == Some(&shown);
        let news = !self.accepted && !passed;
        // A list of nothing never overrules what the deals leave open.
        if self.holds(shown) || (open && agrees && (last || news || self.steady >= SETTLED)) {
            self.start(shown);
            (self.accepted, self.explained) = (!agrees, !agrees);
        } else if open {
            let older = passed && (self.explained || !(self.accepted || agrees));
            // Lists come in order: a net passed before the unexplained position
            // does not explain it.
            if self.explained || !older || self.unexplained.is_none() {
                self.unexplained = (!older).then_some(shown);
            }
        }
    }

    pub(super) fn holds(&self, shown: Decimal) -> bool {
        self.unexplained.is_none() && self.passed.last() == Some(&shown)
    }
}

#[cfg(test)]
#[path = "proof_tests.rs"]
mod tests;
