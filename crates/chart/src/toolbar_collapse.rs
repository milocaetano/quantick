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
#[path = "toolbar_collapse_inline_tests.rs"]
mod toolbar_collapse_inline_tests;

#[cfg(test)]
#[path = "toolbar_collapse_tests.rs"]
mod toolbar_collapse_tests;
