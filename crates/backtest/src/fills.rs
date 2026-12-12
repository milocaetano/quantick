//! The fill model a backtest runs on: the cost flags as given, resolved into
//! the [`FillCosts`] the simulator prices with and the [`LimitFills`] rule
//! the report prints, so every result names the model that produced it.
//!
//! A backtest's resting limits fill one tick through by default, because a
//! touch at full size overstates every limit strategy. `--touch-limits` is
//! the explicit opt-out. Without `--tick-size` there is no tick to trade
//! through, so the default falls back to touch fills and the report says so;
//! an explicit `--conservative-limits` without a tick is still refused.

use crate::error::BacktestError;
use quantick_trading::{Commission, CostsError, FillCosts};
use rust_decimal::Decimal;

/// Which rule decided that a resting limit (an entry or a take profit) filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitFills {
    /// A print one tick through the limit's price: the backtest default.
    Conservative,
    /// A print touching the limit's price, as `--touch-limits` asked.
    Touch,
    /// A touch, because the conservative default had no `--tick-size` to
    /// measure its tick in. The run's limit fills may be optimistic.
    TouchWithoutTick,
}

impl LimitFills {
    /// A stable code for the machine-readable diagnostics.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Conservative => "conservative",
            Self::Touch => "touch",
            Self::TouchWithoutTick => "touch_without_tick",
        }
    }

    /// The report's line naming this rule.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::Conservative => "limit fills: one tick through the limit price (conservative)",
            Self::Touch => "limit fills: on a touch at full size (--touch-limits)",
            Self::TouchWithoutTick => {
                "limit fills: on a touch at full size — no --tick-size to fill one tick \
                 through, so limit results may be optimistic"
            }
        }
    }
}

/// The fill-cost flags as given; [`CostFlags::resolve`] checks they agree.
/// None given is free fills with conservative limits where a tick allows.
#[derive(Debug, Default)]
pub struct CostFlags {
    pub commission_contract: Option<Decimal>,
    pub commission_rate: Option<Decimal>,
    pub slippage_ticks: u32,
    pub tick_size: Option<Decimal>,
    /// `--conservative-limits`: refuse to run without a tick.
    pub conservative_limits: bool,
    /// `--touch-limits`: the explicit opt-out of the conservative default.
    pub touch_limits: bool,
}

impl CostFlags {
    /// The costs these flags describe and the limit rule they run on.
    ///
    /// # Errors
    /// Two commissions, both limit rules, a negative commission, or slippage
    /// or `--conservative-limits` without `--tick-size`.
    pub fn resolve(&self) -> Result<(FillCosts, LimitFills), BacktestError> {
        let commission = match (self.commission_contract, self.commission_rate) {
            (Some(_), Some(_)) => {
                return Err(BacktestError::usage(
                    "--commission-contract and --commission-rate are two ways to charge one \
                     commission; pass one",
                ));
            }
            (Some(points), None) => Commission::PerContract(points),
            (None, Some(rate)) => Commission::PerNotional(rate),
            (None, None) => Commission::Free,
        };
        let fills = match (self.conservative_limits, self.touch_limits) {
            (true, true) => {
                return Err(BacktestError::usage(
                    "--conservative-limits and --touch-limits are two limit-fill rules; pass one",
                ));
            }
            (_, true) => LimitFills::Touch,
            (true, false) => LimitFills::Conservative,
            (false, false) if self.tick_size.is_some() => LimitFills::Conservative,
            (false, false) => LimitFills::TouchWithoutTick,
        };
        let costs = FillCosts::new(
            commission,
            self.slippage_ticks,
            self.tick_size,
            fills == LimitFills::Conservative,
        )
        .map_err(|error| match error {
            CostsError::MissingTick => BacktestError::usage(
                "--slippage-ticks and --conservative-limits need --tick-size <price>",
            ),
            other => BacktestError::usage(other.to_string()),
        })?;
        Ok((costs, fills))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick() -> Option<Decimal> {
        Some(Decimal::from(5))
    }

    fn costs(slippage_ticks: u32, tick_size: Option<Decimal>, conservative: bool) -> FillCosts {
        FillCosts::new(Commission::Free, slippage_ticks, tick_size, conservative)
            .expect("valid costs")
    }

    #[test]
    fn the_limit_flags_resolve_to_the_rule_the_run_uses() {
        let rows = [
            (
                "no flag with a tick is conservative",
                CostFlags {
                    tick_size: tick(),
                    ..CostFlags::default()
                },
                costs(0, tick(), true),
                LimitFills::Conservative,
            ),
            (
                "--touch-limits restores touch fills",
                CostFlags {
                    tick_size: tick(),
                    touch_limits: true,
                    ..CostFlags::default()
                },
                costs(0, tick(), false),
                LimitFills::Touch,
            ),
            (
                "explicit --conservative-limits with a tick",
                CostFlags {
                    tick_size: tick(),
                    conservative_limits: true,
                    ..CostFlags::default()
                },
                costs(0, tick(), true),
                LimitFills::Conservative,
            ),
            (
                "no flag and no tick falls back to a labelled touch",
                CostFlags::default(),
                FillCosts::default(),
                LimitFills::TouchWithoutTick,
            ),
            (
                "--touch-limits needs no tick",
                CostFlags {
                    touch_limits: true,
                    ..CostFlags::default()
                },
                FillCosts::default(),
                LimitFills::Touch,
            ),
        ];
        for (row, flags, costs, fills) in rows {
            assert_eq!(flags.resolve(), Ok((costs, fills)), "{row}");
        }
    }

    #[test]
    fn contradicting_or_tickless_flags_are_refused() {
        let rows = [
            (
                "--conservative-limits without a tick",
                CostFlags {
                    conservative_limits: true,
                    ..CostFlags::default()
                },
                "need --tick-size",
            ),
            (
                "slippage without a tick, even on the touch fallback",
                CostFlags {
                    slippage_ticks: 1,
                    ..CostFlags::default()
                },
                "need --tick-size",
            ),
            (
                "both limit rules",
                CostFlags {
                    tick_size: tick(),
                    conservative_limits: true,
                    touch_limits: true,
                    ..CostFlags::default()
                },
                "pass one",
            ),
            (
                "both commissions",
                CostFlags {
                    commission_contract: Some(Decimal::ONE),
                    commission_rate: Some(Decimal::ONE),
                    ..CostFlags::default()
                },
                "pass one",
            ),
        ];
        for (row, flags, expected) in rows {
            let error = flags.resolve().expect_err(row);
            assert!(error.to_string().contains(expected), "{row}: {error}");
        }
    }
}
