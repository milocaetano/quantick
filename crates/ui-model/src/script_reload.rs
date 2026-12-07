//! Which file-backed indicator scripts changed on disk since their slots last
//! saw them, polled about once a second.
//!
//! Contract: the host keeps the last poll instant and tells the time (`now`);
//! the registry records each changed file as seen before its read, so an
//! unreadable or oversized file is reported once, not every poll. The host
//! sends the returned sources to the owning panes' workers.
use quantick_chart::indicator_registry::{IndicatorRegistry, TabSlot};
use quantick_stores::script_library::ScriptLibrary;
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "script_reload_tests.rs"]
mod script_reload_tests;

/// How often the script files' modification times are read.
pub const SCRIPT_RELOAD_POLL_INTERVAL: Duration = Duration::from_millis(1_000);

/// The watched scripts whose file changed: owner, file name and new text.
pub fn changed_scripts(
    registry: &mut IndicatorRegistry,
    library: &ScriptLibrary,
    last_poll: &mut Instant,
    now: Instant,
) -> Vec<(TabSlot, String, String)> {
    if registry.script_files().is_empty()
        || now.saturating_duration_since(*last_poll) < SCRIPT_RELOAD_POLL_INTERVAL
    {
        return Vec::new();
    }
    *last_poll = now;
    let mut reloads = Vec::new();
    for watch in 0..registry.script_files().len() {
        let (owner, index, seen_mtime) = registry.script_files()[watch];
        let Some((path, mtime)) = library.file_info(index) else {
            continue;
        };
        if mtime == seen_mtime {
            continue;
        }
        registry.observe_script(owner, mtime);
        // The library's read, so the size cap a first load meets holds on reload.
        let Some(read) = library.read(index) else {
            continue;
        };
        match read {
            Ok(text) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                reloads.push((owner, name, text));
            }
            Err(error) => tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "INDICATOR_SCRIPT_UNREADABLE",
                script = %path.display(),
                error = %error,
                action = "reload_skipped",
                "cannot re-read a changed indicator script"
            ),
        }
    }
    reloads
}

/// Log one changed script's reload into its slot.
pub fn log_reload(owner: TabSlot, name: &str) {
    tracing::info!(target: "quantick::app", schema_version = 1_u8,
        event_code = "INDICATOR_SCRIPT_RELOAD", script = %name, tab = owner.tab,
        pane = ?owner.side, action = "recompile_and_replay", "indicator script changed on disk");
}
