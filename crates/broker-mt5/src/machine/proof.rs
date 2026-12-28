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
    /// The trader accepted a position these deals do not lead to.
    accepted: bool,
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

    /// The trader accepts the position listed in place of what the book has. Its
    /// deals may be on their way, or read already with the list behind them.
    pub(super) fn accept(&mut self) {
        (self.accepted, self.steady) = (true, 0);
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
        self.unexplained.take_if(|listed| *listed == net);
    }

    /// The terminal lists `shown`; the book has `booked`, which an
    /// acknowledgement of the trader may have moved. A list may be older than
    /// the deals read with it, so any net they passed explains it.
    pub(super) fn listed(&mut self, shown: Decimal, booked: Decimal) {
        let open = !shown.is_zero();
        let agrees = open && shown == booked;
        if open {
            self.steady = if agrees {
                self.steady.saturating_add(1)
            } else {
                0
            };
        }
        let news = !self.accepted && !self.passed.contains(&shown);
        // A list of nothing never overrules what the deals leave open.
        if self.holds(shown) || (agrees && (news || self.steady >= SETTLED)) {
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
