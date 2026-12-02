//! Which toolbar groups stay inline at a width: the rule, with no widget in it.
//!
//! The painter asks once a frame and draws what comes back; everything folded
//! stays reachable through its overflow menu.

// Width estimates for the overflow rule, in pixels. egui sizes widgets while
// drawing them, so the plan is decided up front from these; they only need to
// be right enough that folding starts before clipping does.
/// Air on each side of a group separator, in pixels, measured to what the
/// eye sees: a button's body, the picker's frame, the tray's glyph.
pub const SEPARATOR_AIR_PX: f32 = 16.0;
pub const SEPARATOR_WIDTH_PX: f32 = 1.0;
/// One group separator with its air. Only drawn separators are counted:
/// one after the picker, one before HISTORY, two around TRADE.
const W_SEPARATOR: f32 = 2.0 * SEPARATOR_AIR_PX + SEPARATOR_WIDTH_PX;
/// SOURCE: the market button (venue letter, symbol, `· venue`, caret) with
/// the venue's full name.
const W_SOURCE_FULL: f32 = 330.0;
/// SOURCE with the venue shrunk to its initial.
const W_SOURCE_SHRUNK: f32 = 240.0;
/// The `History: <target> ▾` split button.
const W_HISTORY: f32 = 150.0;
/// One 28 px icon button (PANELS, or the overflow `⋯`).
const W_ICON: f32 = 28.0;
/// The layout picker, first in the row: its miniature's hit target.
pub const W_PICKER: f32 = 46.0;
/// Which groups stay inline at the current width. Everything folded is
/// reachable through the `⋯` overflow menu instead — never hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CollapsePlan {
    /// PANELS renders as its own icon.
    pub panels_inline: bool,
    /// HISTORY renders as the split button.
    pub history_inline: bool,
    /// TRADE renders as the BUY/SELL pair.
    pub trade_inline: bool,
    /// The feed combo shows its full display name.
    pub feed_full_name: bool,
}

impl CollapsePlan {
    /// Nothing folded.
    pub const FULL: Self = Self {
        panels_inline: true,
        history_inline: true,
        trade_inline: true,
        feed_full_name: true,
    };

    /// Whether the `⋯` menu is needed to reach a folded group. A shrunk feed
    /// name loses no affordance, so it alone needs no overflow.
    #[must_use]
    pub fn overflow_needed(self) -> bool {
        !(self.panels_inline && self.history_inline && self.trade_inline)
    }

    /// Estimated width of the toolbar under this plan. The `⋯` slot is counted
    /// only when something folds, because that is when it is drawn, so folding
    /// PANELS alone saves nothing and the planner folds HISTORY with it.
    /// `trade_width` is TRADE's open-state width (the toolbar's `W_TRADE`); the
    /// layout picker never folds, so it is always counted.
    #[must_use]
    pub fn width(self, trade_width: f32) -> f32 {
        let mut width = W_PICKER + W_SEPARATOR;
        if self.overflow_needed() {
            width += W_ICON;
        }
        width += if self.feed_full_name {
            W_SOURCE_FULL
        } else {
            W_SOURCE_SHRUNK
        };
        if self.history_inline {
            width += W_SEPARATOR + W_HISTORY;
        }
        if self.trade_inline {
            width += 2.0 * W_SEPARATOR + trade_width;
        }
        if self.panels_inline {
            width += W_ICON;
        }
        width
    }
}

/// Decide what folds at `available` width, following the §6 collapse order.
/// The last plan is accepted even when it still overflows — there is nothing
/// left to fold, and the symbol is never a candidate.
#[must_use]
pub fn collapse_plan(available: f32, trade_width: f32) -> CollapsePlan {
    let mut plan = CollapsePlan::FULL;
    let steps: [fn(&mut CollapsePlan); 4] = [
        |plan| plan.panels_inline = false,
        |plan| plan.history_inline = false,
        |plan| plan.trade_inline = false,
        |plan| plan.feed_full_name = false,
    ];
    for fold in steps {
        if plan.width(trade_width) <= available {
            return plan;
        }
        fold(&mut plan);
    }
    plan
}

#[cfg(test)]
mod tests {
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

    /// The app toolbar's horizontal padding, which the plan never sees: `≡`
    /// centred 22 px in on a 28 px target, 12 px after the tray's 30 px target
    /// inking 16 px.
    const ROW_MARGINS: f32 = (22.0 - 28.0 / 2.0) + (12.0 - (30.0 - 16.0) / 2.0);

    /// What the app toolbar takes off for REC: the 196 px button and the 10 px
    /// gap before it.
    const REC_WIDTH: f32 = 196.0 + 10.0;

    /// TRADE's reserved width in the paper desk (`quantick_paper::desk::W_TRADE`):
    /// two 104 px entries, the 152 px close, the 72 px reverse and three 6 px
    /// gaps.
    const W_TRADE: f32 = 2.0 * 104.0 + 152.0 + 72.0 + 3.0 * 6.0;

    /// Every group fits a 1280 px window and a 1920 px one with REC, at
    /// TRADE's reserved width: the tray stays at the right edge.
    #[test]
    fn nothing_folds_at_the_common_window_widths() {
        for available in [
            1280.0 - ROW_MARGINS,
            1920.0 - ROW_MARGINS,
            1920.0 - ROW_MARGINS - REC_WIDTH,
        ] {
            assert_eq!(
                collapse_plan(available, W_TRADE),
                CollapsePlan::FULL,
                "{available} px"
            );
        }
    }

    /// The 1100 px first-launch window, and 1280 px with REC, no longer hold
    /// the full row since the picker and the separators grew: PANELS and
    /// HISTORY fold into `⋯` together and TRADE stays inline.
    #[test]
    fn a_narrow_window_folds_panels_and_history_but_keeps_trade() {
        for available in [1100.0 - ROW_MARGINS, 1280.0 - ROW_MARGINS - REC_WIDTH] {
            let plan = collapse_plan(available, W_TRADE);
            assert!(
                !plan.panels_inline && !plan.history_inline,
                "{available} px"
            );
            assert!(plan.trade_inline, "{available} px");
        }
    }
}
