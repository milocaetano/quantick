use super::*;

fn tick() -> Option<Decimal> {
    Some(Decimal::from(5))
}

fn costs(slippage_ticks: u32, tick_size: Option<Decimal>, conservative: bool) -> FillCosts {
    FillCosts::new(Commission::Free, slippage_ticks, tick_size, conservative).expect("valid costs")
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
