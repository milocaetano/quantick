//! Whether the deals show how the listed position came about. An empty list
//! proves nothing: a terminal that is connecting, just logged in or slow may
//! answer with one while a position is open. A position is proven gone only
//! once the deals took off all that was listed.

use rust_decimal::Decimal;

/// The own net position by its deals alone, bought positive.
#[derive(Debug, Clone, Default)]
pub(super) struct Proof {
    /// Each net the deals made since they last agreed with a list, that one first.
    /// Empty until a position was listed or seen to open: a first list of
    /// nothing may be wrong.
    passed: Vec<Decimal>,
    /// The last position listed, while no deal explains it.
    unexplained: Option<Decimal>,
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
        (self.passed, self.unexplained) = (vec![net], None);
    }

    /// The next deal opens a position: nothing was open before it.
    pub(super) fn opens(&mut self) {
        if self.passed.is_empty() && self.unexplained.is_none() {
            self.start(Decimal::ZERO);
        }
    }

    pub(super) fn deal(&mut self, signed: Decimal) {
        let Some(last) = self.passed.last() else {
            return;
        };
        let net = *last + signed;
        self.passed.push(net);
        self.unexplained.take_if(|listed| *listed == net);
    }

    /// The terminal lists `shown`; the book has `booked`, which an
    /// acknowledgement of the trader may have moved. A list may be older than
    /// the deals read with it, so any net they passed explains it.
    pub(super) fn listed(&mut self, shown: Decimal, booked: Decimal) {
        let open = !shown.is_zero();
        // A list of nothing never overrules what the deals leave open.
        if (open && shown == booked) || self.holds(shown) {
            self.start(shown);
        } else if open {
            self.unexplained = Some(shown).filter(|shown| !self.passed.contains(shown));
        }
    }

    pub(super) fn holds(&self, shown: Decimal) -> bool {
        self.unexplained.is_none() && self.passed.last() == Some(&shown)
    }
}

#[cfg(test)]
#[path = "proof_tests.rs"]
mod tests;
