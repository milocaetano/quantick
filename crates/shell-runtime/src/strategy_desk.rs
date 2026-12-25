//! Read projections for the strategy desk dock tab and detail window.
//!
//! Contract: composes `control-handlers::strategy_desk` reads into
//! `ui-model::strategy_desk` presentation models so `ui-egui` only paints.
//! Owner: `quantick-shell-runtime`.

use quantick_control_handlers::strategy_desk::{self as desk, StrategyDeskHost};
use quantick_session::strategy_desk::Replay;
use quantick_ui_model::strategy_desk::{self as model, Group, Page, StrategyWindow};

/// Build the Strategies dock tab's grouped rail model from the live tabs.
pub fn rail<H: StrategyDeskHost + ?Sized>(host: &mut H) -> Vec<Group> {
    let actions = desk::script_actions(host);
    model::rail(&desk::groups(host), &actions)
}

/// Refresh an open strategy window against the live desk and its instance
/// detail, whose history replays off the frame.
pub fn refresh_window<H: StrategyDeskHost + ?Sized>(host: &mut H, window: &mut StrategyWindow) {
    let groups = desk::groups(host);
    window.read(&groups, |tab, id| {
        desk::instance_detail(host, tab, id, Replay::OffFrame)
    });
}

/// Open a strategy window on `page` over the first armed instance, if any.
pub fn first_window<H: StrategyDeskHost + ?Sized>(
    host: &mut H,
    page: Page,
) -> Option<StrategyWindow> {
    StrategyWindow::first(&desk::groups(host), page)
}
