use super::*;

/// The flat TRADE pair's width — the old `W_TRADE` constant, kept as the
/// tests' baseline now that the group is measured from its labels.
const FLAT_TRADE_W: f32 = 110.0;

/// How many §6 collapse steps a plan has taken. `None` when the plan is
/// not one of the five canonical states — folding out of order.
fn stage(plan: CollapsePlan) -> Option<usize> {
    let states = [
        (true, true, true, true),
        (false, true, true, true),
        (false, false, true, true),
        (false, false, false, true),
        (false, false, false, false),
    ];
    states.iter().position(|&state| {
        state
            == (
                plan.panels_inline,
                plan.history_inline,
                plan.trade_inline,
                plan.feed_full_name,
            )
    })
}

#[test]
fn a_wide_toolbar_folds_nothing() {
    let plan = collapse_plan(10_000.0, FLAT_TRADE_W);
    assert_eq!(stage(plan), Some(0));
    assert!(!plan.overflow_needed());
}

#[test]
fn a_hopeless_width_ends_fully_folded() {
    let plan = collapse_plan(0.0, FLAT_TRADE_W);
    assert_eq!(stage(plan), Some(4));
    assert!(plan.overflow_needed());
}

#[test]
fn folding_follows_the_documented_order_and_never_skips() {
    let mut last_stage = 4;
    // Sweep from narrow to wide: the collapse stage must only decrease,
    // and every plan must be one of the canonical §6 states.
    let mut width = 100.0;
    while width <= 2000.0 {
        let plan = collapse_plan(width, FLAT_TRADE_W);
        let stage = stage(plan).expect("plans fold strictly in the §6 order");
        assert!(
            stage <= last_stage,
            "widening from {width} px must never fold more"
        );
        last_stage = stage;
        width += 10.0;
    }
    assert_eq!(last_stage, 0, "the sweep must reach the unfolded plan");
}

/// PANELS alone would trade its icon for `⋯` and gain nothing, so one
/// pixel short of the full plan folds PANELS and HISTORY together.
#[test]
fn panels_never_fold_alone_for_nothing() {
    let full_width = CollapsePlan::FULL.width(FLAT_TRADE_W);
    let panels_only = CollapsePlan {
        panels_inline: false,
        ..CollapsePlan::FULL
    };
    assert_eq!(panels_only.width(FLAT_TRADE_W), full_width);
    let plan = collapse_plan(full_width - 1.0, FLAT_TRADE_W);
    assert_eq!(stage(plan), Some(2));
    assert!(plan.overflow_needed());
}

/// The plan's budget at both venue widths: one market button, so a
/// re-estimate is a deliberate change here.
#[test]
fn the_market_button_is_budgeted_at_both_venue_widths() {
    let shrunk = CollapsePlan {
        feed_full_name: false,
        ..CollapsePlan::FULL
    };
    assert_eq!(CollapsePlan::FULL.width(FLAT_TRADE_W), 796.0);
    assert_eq!(shrunk.width(FLAT_TRADE_W), 706.0);
}

#[test]
fn a_shrunk_feed_name_alone_never_requires_the_overflow_menu() {
    let plan = CollapsePlan {
        feed_full_name: false,
        ..CollapsePlan::FULL
    };
    assert!(!plan.overflow_needed());
}
