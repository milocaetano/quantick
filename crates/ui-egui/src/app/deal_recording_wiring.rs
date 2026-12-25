//! Window-level wiring for deal recorders.

use quantick_stores::config::AppConfig;

use super::chrome::ChromeState;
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
