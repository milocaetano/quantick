//! Window-level deal-recorder wiring over the tab arrangement.

use std::path::PathBuf;

use quantick_control_wire::command::Invoke;
use quantick_engine::bar_registry::definitions::TRADES;
use quantick_replay::recorder::{self, DealRecorder};
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::config::AppConfig;
use quantick_ui_model::bar_switch::BarSwitchRequest;
use quantick_workspace::arrangement::Arrangement;

use crate::operator_home::operator_paths;

/// Ensure every tab owns a deal recorder for its current feed and symbol.
pub fn ensure<S: TabShell>(
    tabs: &mut Arrangement<Tab<S>>,
    tz_minutes: i32,
    override_default: Option<bool>,
    config: &AppConfig,
    scratch: Option<fn(&str) -> PathBuf>,
) {
    for index in 0..tabs.len() {
        let tab = tabs.runtime_mut(index);
        let market = (tab.core.active.0.as_str(), tab.core.active.1.as_str());
        let available = tab.link.feed_capabilities.deal_counter;
        tab.core
            .deal_recorder
            .retarget(market, tz_minutes, available, |day_cache| {
                let default_on = config.records_by_default(override_default, market.0);
                let dir = match scratch {
                    Some(scratch) => scratch(recorder::DEALS_DIR),
                    None => recorder::resolve_dir(
                        operator_paths().deals_dir.as_deref(),
                        config.deals_dir(),
                        crate::store_home::home,
                    ),
                };
                DealRecorder::with_cache(market.1, dir, default_on, day_cache).for_feed(market.0)
            });
    }
}

/// Save the default and apply it to undecided recorders.
pub fn set_default<S: TabShell>(
    saved: &mut Option<bool>,
    tabs: &mut Arrangement<Tab<S>>,
    on: bool,
) {
    *saved = Some(on);
    for tab in tabs.iter_mut() {
        tab.core.deal_recorder.set_default(on);
    }
}

/// The call *Show as trades* makes: the active tab's focused pane on the
/// `trades` rule its selector retained.
pub fn show_as_trades<S: TabShell>(tabs: &Arrangement<Tab<S>>) -> Invoke {
    let tab = &tabs[tabs.active_index()];
    BarSwitchRequest {
        tab: tabs.active_id(),
        side: tab.focused_side(),
        config: *tab.focused_pane().spec.retained(TRADES.id),
    }
    .call()
}

#[cfg(test)]
#[path = "deal_recording_tests.rs"]
mod deal_recording_tests;
