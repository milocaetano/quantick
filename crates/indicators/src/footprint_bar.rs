//! [`FootprintBar`] — an engine [`Bar`] plus the summary of its footprint
//! ladder that scripts read, and [`HostBar`], what the host accepts.
//!
//! The summary comes only from a ladder captured over the bar's own trades;
//! a bar without one reads `na`. [`BarFootprint::approximated`] is never a
//! source: an inferred spread is not a point of control that traded.

use std::sync::Arc;

use quantick_engine::{Bar, BarFootprint};
use rust_decimal::Decimal;

use crate::bar::{IndicatorBar, to_f64};
use crate::script_flow::{BarFlow, Footprint, FootprintMissing, FootprintRows};

/// An engine bar with its footprint summary.
#[derive(Debug, Clone, PartialEq)]
pub struct FootprintBar {
    pub bar: Bar,
    /// Price of the ladder's point of control (`poc` in scripts): the lower
    /// edge of its heaviest row, at the ladder's row width. `None` when the
    /// bar has no footprint or its ladder holds no volume.
    pub poc: Option<Decimal>,
    /// The order-flow data a script may name in `data`.
    pub flow: BarFlow,
}

impl FootprintBar {
    /// Summarise `footprint`, the ladder of exactly the trades in `bar`.
    #[must_use]
    pub fn new(bar: Bar, footprint: Option<&BarFootprint>) -> Self {
        let poc = footprint.and_then(|ladder| ladder.poc().map(|row| ladder.bucket_price(row)));
        let footprint = footprint
            .map_or(Footprint::Missing(FootprintMissing::NoLadder), |ladder| {
                Footprint::Rows(Arc::new(FootprintRows::of(ladder)))
            });
        Self {
            bar,
            poc,
            flow: BarFlow {
                footprint,
                ..BarFlow::default()
            },
        }
    }

    /// A bar whose only ladder is spread from its own summary, for a
    /// consumer that holds no other: `poc` reads `na` and `footprint` reads
    /// `null`, `approximated`.
    #[must_use]
    pub fn approximated(bar: Bar) -> Self {
        Self {
            bar,
            poc: None,
            flow: BarFlow {
                footprint: Footprint::Missing(FootprintMissing::Approximated),
                ..BarFlow::default()
            },
        }
    }

    /// A bar with a point of control `poc`, handed over without its ladder.
    #[must_use]
    pub fn with_poc(bar: Bar, poc: Option<Decimal>) -> Self {
        Self {
            bar,
            poc,
            flow: BarFlow::default(),
        }
    }
}

impl From<Bar> for FootprintBar {
    /// A bar with no footprint: every summary field reads `na`.
    fn from(bar: Bar) -> Self {
        Self::new(bar, None)
    }
}

impl From<&FootprintBar> for IndicatorBar {
    fn from(bar: &FootprintBar) -> Self {
        Self {
            poc: bar.poc.map(to_f64),
            flow: bar.flow.clone(),
            ..Self::from(&bar.bar)
        }
    }
}

/// A bar the [`IndicatorHost`](crate::IndicatorHost) can commit or preview:
/// projected once, at the crate boundary, into an [`IndicatorBar`].
pub trait HostBar {
    /// The f64 projection scripts and natives read.
    fn project(&self) -> IndicatorBar;
}

impl HostBar for Bar {
    fn project(&self) -> IndicatorBar {
        IndicatorBar::from(self)
    }
}

impl HostBar for FootprintBar {
    fn project(&self) -> IndicatorBar {
        IndicatorBar::from(self)
    }
}

#[cfg(test)]
mod tests;
