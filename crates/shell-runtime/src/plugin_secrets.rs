//! What a start of a plugin's process is handed: the saved settings of
//! `quantick_stores::plugin_settings` and the secrets of the system's store.
//! Also the `plugin.settings.*` calls' host: that store, this process's
//! environment and the restart of a data plugin with its tabs.

use std::path::{Path, PathBuf};

use quantick_control_handlers::plugin_list::settings::PluginSettingsPort;
use quantick_control_handlers::tab_doors::TabHooks;
use quantick_platform::credentials::{self, CredentialError};
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_sources::plugin::Secret;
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

    fn restart(&mut self, plugin: &str) -> usize {
        // First: a tab reconnected below starts only once the old process is gone.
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
        })
    }
}

/// Have every start of a plugin's process handed its settings.
pub(crate) fn install() {
    quantick_feed::set_plugin_child_settings(Box::new(|manifest, data_dir, install_dir| {
        let (settings, problems) =
            child_settings(manifest, data_dir, install_dir, &SystemStore, &inherited);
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
    }));
}
