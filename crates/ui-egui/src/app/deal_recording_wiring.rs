//! Window-level wiring for deal recorders.

use quantick_control_handlers::deal_recorder::DealRecordingPort;

use crate::config::AppConfig;
use crate::deal_recording::{self, DealRecorder};

use super::ArrangementHost;
use super::chrome::ChromeState;
use super::workspace_calls::WorkspaceCalls;
use super::workspace_runtime::WorkspaceRuntime;

fn recorder_for(
    chrome: &ChromeState,
    config: &AppConfig,
    (feed_id, symbol): (&str, &str),
    day_cache: deal_recording::DayCache,
) -> DealRecorder {
    #[cfg(any(feature = "scenario-harness", test))]
    let scripted = chrome.harness.deal_recording_default();
    #[cfg(not(any(feature = "scenario-harness", test)))]
    let scripted = None;
    let default_on = config.records_by_default(scripted.or(chrome.record_deals), feed_id);
    let dir = deal_recording::resolve_dir(config.deals_dir());
    DealRecorder::with_cache(symbol, dir, default_on, day_cache).for_feed(feed_id)
}

/// Ensure every tab owns a recorder for its current feed and symbol.
pub(super) fn ensure(runtime: &mut WorkspaceRuntime, chrome: &ChromeState, config: &AppConfig) {
    let tz_minutes = runtime.tz.minutes();
    for index in 0..runtime.tabs.len() {
        let tab = runtime.tabs.runtime_mut(index);
        let market = (tab.core.active.0.as_str(), tab.core.active.1.as_str());
        let available = tab.link.feed_capabilities.borrow().deal_counter;
        tab.core
            .deal_recorder
            .retarget(market, tz_minutes, available, |day_cache| {
                recorder_for(chrome, config, market, day_cache)
            });
    }
}

/// Save the default and apply it to undecided recorders.
pub(crate) fn set_default(saved: &mut Option<bool>, tabs: &mut ArrangementHost, on: bool) {
    *saved = Some(on);
    for tab in tabs.iter_mut() {
        tab.core.deal_recorder.set_default(on);
    }
}

impl WorkspaceCalls<'_> {
    /// The REC popover's act on the active tab; a refusal reaches the toast.
    pub(super) fn apply_deal_recording(&mut self, action: deal_recording::DealRecordingAction) {
        if let Err(refusal) = self.runtime.active_tab_mut().apply_deal_recording(action) {
            let now = std::time::Instant::now();
            crate::surfaces::toast::note(&mut self.surfaces.toast, refusal.to_string(), now);
        }
    }
}

/// `feed.deal_recording.set` reaches each tab's own recorder.
impl DealRecordingPort for WorkspaceCalls<'_> {
    fn deal_recorder(
        &mut self,
        index: usize,
    ) -> Option<&mut dyn quantick_control_handlers::deal_recorder::DealRecorder> {
        Some(self.runtime.tabs.get_mut(index)?)
    }
}
