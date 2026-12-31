//! A program plugin can do whatever its user can, so one never seen on this
//! computer starts switched off.
//!
//! "Seen" is: it has a switch in the state file, or it was installed the first
//! time quantick started with this rule. That start writes the second down as
//! switches, then [`PROGRAMS_BASELINE_FILE`]: a file of its own, which an older
//! quantick rewriting the state file leaves alone.

use super::*;

/// Present once the program plugins already in use were written down.
pub const PROGRAMS_BASELINE_FILE: &str = "programs-baseline";

/// Whether a program plugin with no switch is off.
pub(super) fn asks_first(plugins_root: &Path) -> bool {
    plugins_root.join(PROGRAMS_BASELINE_FILE).exists()
}

/// Once per data folder: switch on, in writing, every program plugin installed
/// now and never switched. Stopped half way, the next start does it again. A
/// failure leaves every unswitched plugin on, as before, and is logged.
pub(crate) fn take_baseline(plugins_root: &Path) {
    if asks_first(plugins_root) {
        return;
    }
    if let Err(error) = write_baseline(plugins_root) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "PLUGIN_BASELINE_NOT_WRITTEN",
            %error,
            action = "plugins_stay_on",
            "could not write down the plugins already in use"
        );
    }
}

fn write_baseline(plugins_root: &Path) -> Result<(), StoreError> {
    let registry = PluginRegistry::discover(plugins_root);
    // A folder that would not list may hide plugins in use: try again next start.
    let mut problems = registry.diagnostics().iter();
    if problems.any(|problem| problem.path == plugins_root) {
        return Ok(());
    }
    let mut ignored = Vec::new();
    let mut state = load_state_file(plugins_root, &mut ignored);
    // A shipped one needs no line: it is on without one.
    let programs = registry.installed().iter().filter(|plugin| {
        plugin.install_dir.parent() == Some(plugins_root) && !plugin.manifest.is_scripts()
    });
    for plugin in programs {
        state
            .enabled
            .entry(plugin.manifest.id.clone())
            .or_insert(true);
    }
    // Also makes the folder, for the file below.
    save_state_file(plugins_root, &state)?;
    let path = plugins_root.join(PROGRAMS_BASELINE_FILE);
    let text = "A program plugin first seen after this file was written starts off.\n";
    crate::atomic_write::atomic_write(&path, text)
        .map_err(|e| StoreError::io(format!("could not write '{}'", path.display()), e))
}

impl PluginRegistry {
    /// One line for each program plugin that is off only because it is new.
    pub(crate) fn new_programs(&self) -> impl Iterator<Item = String> {
        let off = (self.installed.iter())
            .filter(|plugin| !plugin.enabled && !plugin.manifest.is_scripts());
        let new = off.filter(|plugin| !self.switches.contains_key(&plugin.manifest.id));
        new.map(|plugin| {
            let name = &plugin.manifest.name;
            format!(
                "{name} is new here, so it is off and has not started. To use it, turn it on \
                 in the Plugins panel and restart quantick."
            )
        })
    }
}
