//! Window-level wiring for deal recorders.

use quantick_replay::recorder;
use quantick_stores::config::AppConfig;

use super::chrome::ChromeState;
use super::workspace_calls::WorkspaceCalls;
use super::workspace_runtime::WorkspaceRuntime;

/// Ensure every tab owns a recorder for its current feed and symbol.
pub(super) fn ensure(runtime: &mut WorkspaceRuntime, chrome: &ChromeState, config: &AppConfig) {
    #[cfg(any(feature = "scenario-harness", test))]
    let scripted = chrome.harness.deal_recording_default();
    #[cfg(not(any(feature = "scenario-harness", test)))]
    let scripted = None;
    quantick_shell_runtime::deal_recording::ensure(
        &mut runtime.tabs,
        runtime.tz.minutes(),
        scripted.or(chrome.record_deals),
        config,
        crate::store_home::SCRATCH,
    );
}

impl WorkspaceCalls<'_> {
    /// The REC popover's act on the active tab; a refusal reaches the toast.
    pub(super) fn apply_deal_recording(&mut self, action: recorder::DealRecordingAction) {
        if let Err(refusal) = self.runtime.active_tab_mut().apply_deal_recording(action) {
            let now = quantick_shell_runtime::metrics::instant_now();
            crate::surfaces::toast::note(&mut self.surfaces.toast, refusal.to_string(), now);
        }
    }
}
