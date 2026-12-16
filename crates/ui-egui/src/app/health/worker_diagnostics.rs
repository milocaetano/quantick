//! Internal owner attribution at the existing health-summary cadence.
use quantick_chart::health_summary::record_worker_progress;

// Preserve the existing health-summary sampling cadence for every worker owner.
const SUMMARY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

pub(super) fn emit_if_due(
    tabs: &crate::app::arrangement_host::ArrangementHost,
    elapsed: std::time::Duration,
) -> bool {
    if elapsed < SUMMARY_INTERVAL {
        return false;
    }
    if !tracing::enabled!(target: "quantick::app", tracing::Level::INFO) {
        return true;
    }
    for (tab_id, tab) in tabs.iter_with_ids() {
        for (pane, side) in tab.panes() {
            for (kind, progress) in pane.workers() {
                record_worker_progress(tab_id, pane.id, side.index(), kind, &progress);
            }
        }
    }
    true
}
