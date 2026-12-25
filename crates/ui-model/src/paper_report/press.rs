//! What a press on a Trades ledger row asks: which trade is picked, what the
//! chart centres on and which row opens to its exits.

use quantick_paper::report::ledger_rows::{Exit, Item};
use quantick_paper::report::sessions::{SessionKey, TradeRef};

use super::{LedgerAction, RowInput};

/// The ledger's standing pick and the chart it lists beside.
#[derive(Clone, Copy)]
pub struct Picks<'a> {
    /// This session's picked trade.
    pub selected: Option<usize>,
    /// The picked saved trade.
    pub saved: Option<&'a (SessionKey, TradeRef)>,
    /// The chart's instrument.
    pub chart: &'a str,
}

impl Picks<'_> {
    #[must_use]
    pub fn holds(&self, exit: &Exit<'_>) -> bool {
        match exit.live {
            Some(index) => self.selected == Some(index),
            None => (exit.meta.session.zip(self.saved))
                .is_some_and(|(key, (at, trade))| key == at && exit.meta.trade_ref == *trade),
        }
    }
}

/// Which trade one exit row names.
#[derive(Debug, PartialEq, Eq)]
pub enum RowPick {
    Live(usize),
    Saved(Option<(SessionKey, TradeRef)>),
}

impl RowPick {
    #[must_use]
    pub fn of(exit: &Exit<'_>) -> Self {
        exit.live.map_or_else(
            || Self::Saved((exit.meta.session).map(|key| (key.clone(), exit.meta.trade_ref))),
            Self::Live,
        )
    }
}

impl RowInput {
    /// A click on a trade's row. A grouped one opens or closes and its pick
    /// follows; a single one toggles its pick.
    pub fn press_trade(&mut self, item: &Item<'_>, expanded: bool, picks: Picks<'_>) {
        let want = if item.exits.len() > 1 {
            self.expand = Some((item.position(), !expanded));
            !expanded
        } else {
            !item.exits.iter().any(|exit| picks.holds(exit))
        };
        self.pick(item, item.pick(), want, picks.chart);
    }

    /// A click on one exit line.
    pub fn press_exit(&mut self, item: &Item<'_>, exit: &Exit<'_>, picks: Picks<'_>) {
        self.pick(item, exit, !picks.holds(exit), picks.chart);
    }

    /// The row's "Center on chart" link.
    pub fn center_on(&mut self, item: &Item<'_>) {
        let (opened, closed) = (item.total.opened_ms, item.total.closed_ms);
        self.navigate = Some(LedgerAction::Navigate(opened, closed));
    }

    fn pick(&mut self, item: &Item<'_>, exit: &Exit<'_>, want: bool, chart: &str) {
        match RowPick::of(exit) {
            RowPick::Live(index) => {
                self.select = Some(want.then_some(index));
                self.navigate = want.then_some(LedgerAction::centre(&item.total));
            }
            RowPick::Saved(pick) => {
                // Another market's row never moves this chart.
                let here = want && pick.is_some() && item.symbol == chart;
                self.select_saved = Some(pick.filter(|_| want));
                self.navigate = here.then_some(LedgerAction::centre(&item.total));
            }
        }
    }
}
