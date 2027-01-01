//! What a start of a plugin's process is handed: the saved settings of
//! `quantick_stores::plugin_settings` and the secrets of the system's store.
//! Also the `plugin.settings.*` calls' host: that store, this process's
//! environment and the restart of a data plugin with its tabs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use quantick_control_handlers::plugin_list::settings::{
    FormSlot, PluginSettingsPort, sends_orders,
};
use quantick_control_handlers::tab_doors::TabHooks;
use quantick_platform::credentials::{self, CredentialError};
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_sources::plugin::{ChildSettings, PluginManifest, Secret};
use quantick_stores::StoreError;
use quantick_stores::config::AppConfig;
use quantick_stores::plugin_settings::{SecretVault, child_settings};
use quantick_workspace::arrangement::Arrangement;

use crate::workspace_owners::WorkspaceOwners;

/// The system's credential store.
struct SystemStore;

impl SecretVault for SystemStore {
    fn read(&self, name: &str) -> Result<Option<Secret>, StoreError> {
        match credentials::read(name) {
            Ok(held) => Ok(held.map(Secret::new)),
            // No store: nothing was ever saved in one.
            Err(CredentialError::Unsupported) => Ok(None),
            Err(error) => Err(refused(error)),
        }
    }

    fn write(&self, name: &str, secret: &Secret) -> Result<(), StoreError> {
        credentials::write(name, secret.expose()).map_err(refused)
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        credentials::delete(name).map_err(refused)
    }
}

fn refused(error: CredentialError) -> StoreError {
    StoreError::invalid(error.to_string())
}

fn inherited(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The workspace's tabs, for a restart to reconnect.
struct Processes<'a, S: TabShell> {
    tabs: &'a mut Arrangement<Tab<S>>,
    config: &'a AppConfig,
    form: &'a mut FormSlot,
    form_edited: bool,
}

impl<S: TabShell> PluginSettingsPort for Processes<'_, S> {
    fn data_dir(&self, plugin: &str, install_dir: &Path) -> Option<PathBuf> {
        quantick_feed::plugin_data_path(plugin, install_dir)
    }

    fn vault(&self) -> &dyn SecretVault {
        &SystemStore
    }

    fn inherited(&self, name: &str) -> Option<String> {
        inherited(name)
    }

    fn launched(&self, plugin: &str) -> Option<(PluginManifest, PathBuf)> {
        quantick_feed::plugin::installed(plugin).filter(|(manifest, _)| manifest.id == plugin)
    }

    fn form(&mut self) -> &mut FormSlot {
        self.form
    }

    fn form_edited(&self) -> bool {
        self.form_edited
    }

    fn restart(&mut self, plugin: &str) -> usize {
        // First: a tab reconnected below starts only once the old process's stop
        // is over.
        quantick_feed::plugin::restart(plugin);
        let mut reconnected = 0;
        for tab in self.tabs.iter_mut() {
            let feed = self.config.feed(&tab.core.feed_id);
            let on_it = feed.and_then(|feed| feed.installed.as_ref());
            // A tab playing a recording refuses, and is left alone.
            if on_it.is_some_and(|manifest| manifest.id == plugin) {
                reconnected += usize::from(tab.reconnect_feed(self.config));
            }
        }
        reconnected
    }
}

impl<'a, S: TabHooks + 'static, C> From<WorkspaceOwners<'a, S, C>>
    for Box<dyn PluginSettingsPort + 'a>
{
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        Box::new(Processes {
            tabs: &mut owners.runtime.tabs,
            config: owners.config,
            form_edited: owners.runtime.plugin_panel.form_edited(),
            form: &mut owners.runtime.plugin_panel.slot,
        })
    }
}

/// What this run's first start of each plugin that sends orders was handed.
/// Every later one, data process included, gets the same, so both sides stay on
/// one account until quantick is started again.
#[derive(Default)]
struct FirstStarts(Mutex<BTreeMap<String, ChildSettings>>);

impl FirstStarts {
    fn handed(
        &self,
        manifest: &PluginManifest,
        read: impl FnOnce() -> ChildSettings,
    ) -> ChildSettings {
        if !sends_orders(manifest) {
            return read();
        }
        // Held while reading: two first starts at once get one answer.
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.entry(manifest.id.clone()).or_insert_with(read).copy()
    }
}

/// Have every start of a plugin's process handed its settings.
pub(crate) fn install() {
    let first = FirstStarts::default();
    quantick_feed::set_plugin_child_settings(Box::new(move |manifest, data_dir, install_dir| {
        first.handed(manifest, || {
            read(manifest, data_dir, install_dir, &SystemStore)
        })
    }));
}

fn read(
    manifest: &PluginManifest,
    data_dir: &Path,
    install_dir: &Path,
    vault: &dyn SecretVault,
) -> ChildSettings {
    let (settings, problems) = child_settings(manifest, data_dir, install_dir, vault, &inherited);
    for problem in problems {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "PLUGIN_SETTINGS_PROBLEM",
            plugin_id = %manifest.id,
            problem,
            "a plugin setting is not handed over"
        );
    }
    settings
}

#[cfg(test)]
#[path = "plugin_secrets_tests.rs"]
mod tests;
