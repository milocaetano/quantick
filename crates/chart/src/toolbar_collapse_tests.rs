//! The collapse plan at the app toolbar's real window widths. The app pins
//! the widths below in `the_collapse_tests_widths_are_the_toolbar_s`.

use super::*;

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
