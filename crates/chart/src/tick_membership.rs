//! Exact retained ordinal ranges from the canonical tick builder's decisions.
use std::ops::Range;

#[derive(Debug, Default)]
pub struct TickMembership {
    closed: Vec<Range<usize>>,
    start: usize,
    next: usize,
    openings: quantick_orderflow::history::RecordedOpenings,
    opening_anchors: quantick_orderflow::history::RecordedOpeningAnchors,
}

impl TickMembership {
    /// Whether bars of `spec` keep exact membership: only fixed tick bars,
    /// which admit every print.
    #[must_use]
    pub fn applies_to(spec: &quantick_engine::bar_registry::BarConfiguration) -> bool {
        spec.id() == "tick"
    }

    pub(crate) fn observe(
        &mut self,
        admitted: bool,
        closed: bool,
        included: bool,
        trade: &quantick_engine::Trade,
    ) {
        if trade.quantity > rust_decimal::Decimal::ZERO {
            self.openings.observe(trade.timestamp_ms);
            self.opening_anchors.observe(trade.timestamp_ms, self.next);
        }
        // This owner is installed only for fixed tick bars, which admit every print.
        debug_assert!(admitted);
        if closed && !included {
            self.closed.push(self.start..self.next);
            self.start = self.next;
        }
        self.next += 1;
        if closed && included {
            self.closed.push(self.start..self.next);
            self.start = self.next;
        }
    }

    /// Canonical slot and accepted ordinal for one retained source ordinal.
    #[must_use]
    pub fn locate(&self, ordinal: usize) -> Option<(usize, usize)> {
        let slot = self.closed.partition_point(|range| range.end <= ordinal);
        let range = self.range(slot)?;
        range
            .contains(&ordinal)
            .then_some((slot, ordinal - range.start))
    }

    pub fn opening_windows(&self) -> &[i64] {
        self.openings.windows()
    }

    pub fn opening_ordinals(&self) -> impl Iterator<Item = usize> + '_ {
        self.opening_anchors.ordinals()
    }

    #[must_use]
    pub fn opening(&self, timestamp_ms: i64) -> bool {
        self.openings.contains(timestamp_ms)
    }

    #[must_use]
    pub fn range(&self, slot: usize) -> Option<Range<usize>> {
        self.closed.get(slot).cloned().or_else(|| {
            (slot == self.closed.len() && self.next > self.start).then_some(self.start..self.next)
        })
    }
}

#[cfg(test)]
#[path = "tick_membership_tests.rs"]
mod tick_membership_tests;
