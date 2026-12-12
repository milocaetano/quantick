//! Headless Plugins Manager UI model.
//!
//! Owns view state, input validation, and intent-to-effect transitions for
//! browsing, installing, configuring, and controlling out-of-process provider
//! plugins. Strictly headless: no egui, no I/O, no async, and no clock.
//!
//! Credentials are never stored in state or emitted in effects; settings
//! reference environment variable names (`username_env`, `password_env`,
//! `software_key_env`) and reject raw secret values.

use crate::error::ModelError;
use quantick_sources::plugin::PluginDataMode;
use quantick_sources::plugin_catalog::PluginCatalogEntry;

/// Active tab inside the Plugins Manager surface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PluginsTab {
    /// Manage already-installed provider plugins.
    #[default]
    Installed,
    /// Search the catalog or side-load a plugin from a local folder.
    Browse,
}

/// Live runtime status reported by the host for an installed plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PluginRuntimeStatus {
    #[default]
    Stopped,
    Connecting,
    Connected,
    Reconnecting,
    Attention {
        headline: String,
        next_step: String,
    },
}

/// Read-only projection of an installed plugin shown in the Installed tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPluginRow {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub version: String,
    pub enabled: bool,
    pub status: PluginRuntimeStatus,
    pub data_mode: PluginDataMode,
    pub default_symbols: Vec<String>,
    pub hosts: Vec<String>,
    pub username_env: String,
    pub password_env: String,
    pub software_key_env: Option<String>,
}

/// Editable non-secret settings draft for the selected plugin.
///
/// Stores environment variable names for credentials rather than raw secrets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginSettingsDraft {
    pub hosts_text: String,
    pub username_env: String,
    pub password_env: String,
    pub software_key_env: String,
    pub dirty: bool,
}

impl PluginSettingsDraft {
    /// Initialize a clean draft from an installed plugin projection.
    #[must_use]
    pub fn from_row(row: &InstalledPluginRow) -> Self {
        Self {
            hosts_text: row.hosts.join("\n"),
            username_env: row.username_env.clone(),
            password_env: row.password_env.clone(),
            software_key_env: row.software_key_env.clone().unwrap_or_default(),
            dirty: false,
        }
    }
}

/// Headless presentation state for the Plugins Manager surface.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginsState {
    pub open: bool,
    pub active_tab: PluginsTab,
    pub search_query: String,
    pub local_install_path: String,
    pub installed: Vec<InstalledPluginRow>,
    pub catalog: Vec<PluginCatalogEntry>,
    pub selected_plugin_id: Option<String>,
    pub settings_draft: Option<PluginSettingsDraft>,
    pub last_error: Option<String>,
    pub last_notice: Option<String>,
}

/// User actions and host snapshots entering the Plugins Manager model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginsIntent {
    Open,
    Close,
    SelectTab(PluginsTab),
    SetSearchQuery(String),
    SetLocalInstallPath(String),
    SelectPlugin(Option<String>),
    InstallFromCatalog {
        plugin_id: String,
    },
    InstallFromLocalPath,
    SetEnabled {
        plugin_id: String,
        enabled: bool,
    },
    RestartPlugin {
        plugin_id: String,
    },
    UninstallPlugin {
        plugin_id: String,
    },
    UpdateSettingsDraft {
        hosts_text: String,
        username_env: String,
        password_env: String,
        software_key_env: String,
    },
    SaveSettings {
        plugin_id: String,
    },
    SyncSnapshot {
        installed: Vec<InstalledPluginRow>,
        catalog: Vec<PluginCatalogEntry>,
    },
    ReportOutcome {
        ok: bool,
        message: String,
    },
}

/// Typed host commands emitted by [`PluginsState::update`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginsEffect {
    RefreshCatalog {
        query: String,
    },
    InstallFromCatalog {
        plugin_id: String,
    },
    InstallFromPath {
        path: String,
    },
    SetEnabled {
        plugin_id: String,
        enabled: bool,
    },
    RestartPlugin {
        plugin_id: String,
    },
    UninstallPlugin {
        plugin_id: String,
    },
    SavePluginSettings {
        plugin_id: String,
        hosts: Vec<String>,
        username_env: String,
        password_env: String,
        software_key_env: Option<String>,
    },
}

impl PluginsState {
    /// Whether `plugin_id` is present in the installed snapshot.
    #[must_use]
    pub fn is_installed(&self, plugin_id: &str) -> bool {
        self.installed.iter().any(|row| row.id == plugin_id)
    }

    /// Currently selected installed plugin, if any.
    #[must_use]
    pub fn selected_plugin(&self) -> Option<&InstalledPluginRow> {
        let id = self.selected_plugin_id.as_deref()?;
        self.installed.iter().find(|row| row.id == id)
    }

    /// Filter catalog entries by `search_query` using case-insensitive ASCII
    /// substring matching against `id`, `name`, `short_name`, `description`,
    /// and `default_symbols`.
    #[must_use]
    pub fn filtered_catalog(&self) -> Vec<&PluginCatalogEntry> {
        let needle = self.search_query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return self.catalog.iter().collect();
        }
        self.catalog
            .iter()
            .filter(|entry| {
                entry.id.to_ascii_lowercase().contains(&needle)
                    || entry.name.to_ascii_lowercase().contains(&needle)
                    || entry.short_name.to_ascii_lowercase().contains(&needle)
                    || entry.description.to_ascii_lowercase().contains(&needle)
                    || entry
                        .default_symbols
                        .iter()
                        .any(|sym| sym.to_ascii_lowercase().contains(&needle))
            })
            .collect()
    }

    /// Apply `intent` deterministically and return any host effects to perform.
    pub fn update(&mut self, intent: PluginsIntent) -> Vec<PluginsEffect> {
        match intent {
            PluginsIntent::Open => {
                self.open = true;
                self.last_error = None;
                vec![PluginsEffect::RefreshCatalog {
                    query: self.search_query.clone(),
                }]
            }
            PluginsIntent::Close => {
                self.open = false;
                Vec::new()
            }
            PluginsIntent::SelectTab(tab) => {
                self.active_tab = tab;
                self.last_error = None;
                if tab == PluginsTab::Browse {
                    vec![PluginsEffect::RefreshCatalog {
                        query: self.search_query.clone(),
                    }]
                } else {
                    Vec::new()
                }
            }
            PluginsIntent::SetSearchQuery(query) => {
                self.search_query = query.clone();
                vec![PluginsEffect::RefreshCatalog { query }]
            }
            PluginsIntent::SetLocalInstallPath(path) => {
                self.local_install_path = path;
                self.last_error = None;
                Vec::new()
            }
            PluginsIntent::SelectPlugin(plugin_id) => {
                self.select_plugin(plugin_id);
                Vec::new()
            }
            PluginsIntent::InstallFromCatalog { plugin_id } => self.install_from_catalog(plugin_id),
            PluginsIntent::InstallFromLocalPath => self.install_from_local_path(),
            PluginsIntent::SetEnabled { plugin_id, enabled } => {
                self.set_enabled(plugin_id, enabled)
            }
            PluginsIntent::RestartPlugin { plugin_id } => self.restart_plugin(plugin_id),
            PluginsIntent::UninstallPlugin { plugin_id } => self.uninstall_plugin(plugin_id),
            PluginsIntent::UpdateSettingsDraft {
                hosts_text,
                username_env,
                password_env,
                software_key_env,
            } => {
                self.settings_draft = Some(PluginSettingsDraft {
                    hosts_text,
                    username_env,
                    password_env,
                    software_key_env,
                    dirty: true,
                });
                self.last_error = None;
                Vec::new()
            }
            PluginsIntent::SaveSettings { plugin_id } => self.save_settings(plugin_id),
            PluginsIntent::SyncSnapshot { installed, catalog } => {
                self.sync_snapshot(installed, catalog);
                Vec::new()
            }
            PluginsIntent::ReportOutcome { ok, message } => {
                if ok {
                    self.last_notice = Some(message);
                    self.last_error = None;
                } else {
                    self.last_error = Some(message);
                    self.last_notice = None;
                }
                Vec::new()
            }
        }
    }

    fn set_error(&mut self, message: impl Into<String>) {
        self.last_error = Some(message.into());
        self.last_notice = None;
    }

    fn select_plugin(&mut self, plugin_id: Option<String>) {
        self.last_error = None;
        let Some(id) = plugin_id else {
            self.selected_plugin_id = None;
            self.settings_draft = None;
            return;
        };
        if let Some(row) = self.installed.iter().find(|row| row.id == id) {
            self.settings_draft = Some(PluginSettingsDraft::from_row(row));
            self.selected_plugin_id = Some(id);
        } else {
            self.selected_plugin_id = None;
            self.settings_draft = None;
            self.set_error(format!("Plugin '{id}' is not installed."));
        }
    }

    fn install_from_catalog(&mut self, plugin_id: String) -> Vec<PluginsEffect> {
        let plugin_id = plugin_id.trim().to_string();
        if plugin_id.is_empty() {
            self.set_error("Plugin id must not be empty.");
            return Vec::new();
        }
        if self.is_installed(&plugin_id) {
            self.set_error(format!("Plugin '{plugin_id}' is already installed."));
            return Vec::new();
        }
        if !self.catalog.iter().any(|entry| entry.id == plugin_id) {
            self.set_error(format!(
                "Plugin '{plugin_id}' was not found in the catalog."
            ));
            return Vec::new();
        }
        self.last_error = None;
        self.last_notice = None;
        vec![PluginsEffect::InstallFromCatalog { plugin_id }]
    }

    fn install_from_local_path(&mut self) -> Vec<PluginsEffect> {
        let path = self.local_install_path.trim().to_string();
        if path.is_empty() {
            self.set_error("Enter a local plugin folder path before installing.");
            return Vec::new();
        }
        self.last_error = None;
        self.last_notice = None;
        vec![PluginsEffect::InstallFromPath { path }]
    }

    fn set_enabled(&mut self, plugin_id: String, enabled: bool) -> Vec<PluginsEffect> {
        let Some(row) = self.installed.iter().find(|row| row.id == plugin_id) else {
            self.set_error(format!("Plugin '{plugin_id}' is not installed."));
            return Vec::new();
        };
        if row.enabled == enabled {
            return Vec::new();
        }
        self.last_error = None;
        vec![PluginsEffect::SetEnabled { plugin_id, enabled }]
    }

    fn restart_plugin(&mut self, plugin_id: String) -> Vec<PluginsEffect> {
        if !self.is_installed(&plugin_id) {
            self.set_error(format!("Plugin '{plugin_id}' is not installed."));
            return Vec::new();
        }
        self.last_error = None;
        vec![PluginsEffect::RestartPlugin { plugin_id }]
    }

    fn uninstall_plugin(&mut self, plugin_id: String) -> Vec<PluginsEffect> {
        if !self.is_installed(&plugin_id) {
            self.set_error(format!("Plugin '{plugin_id}' is not installed."));
            return Vec::new();
        }
        self.last_error = None;
        vec![PluginsEffect::UninstallPlugin { plugin_id }]
    }

    fn save_settings(&mut self, plugin_id: String) -> Vec<PluginsEffect> {
        if !self.is_installed(&plugin_id) {
            self.set_error(format!("Plugin '{plugin_id}' is not installed."));
            return Vec::new();
        }
        if self.selected_plugin_id.as_deref() != Some(plugin_id.as_str()) {
            self.set_error(format!("No settings draft open for plugin '{plugin_id}'."));
            return Vec::new();
        }
        let Some(draft) = self.settings_draft.as_ref() else {
            self.set_error(format!("No settings draft open for plugin '{plugin_id}'."));
            return Vec::new();
        };

        let hosts = parse_hosts(&draft.hosts_text);
        if hosts.is_empty() {
            self.set_error("At least one host is required.");
            return Vec::new();
        }

        let username_env = draft.username_env.trim().to_string();
        let password_env = draft.password_env.trim().to_string();
        let software_key_env_trimmed = draft.software_key_env.trim();
        let software_key_env =
            (!software_key_env_trimmed.is_empty()).then(|| software_key_env_trimmed.to_string());

        if let Err(err) = validate_env_var_name("username_env", &username_env) {
            self.set_error(err.to_string());
            return Vec::new();
        }
        if let Err(err) = validate_env_var_name("password_env", &password_env) {
            self.set_error(err.to_string());
            return Vec::new();
        }
        if let Some(ref key_env) = software_key_env
            && let Err(err) = validate_env_var_name("software_key_env", key_env)
        {
            self.set_error(err.to_string());
            return Vec::new();
        }

        if let Some(draft) = self.settings_draft.as_mut() {
            draft.dirty = false;
        }
        self.last_error = None;
        vec![PluginsEffect::SavePluginSettings {
            plugin_id,
            hosts,
            username_env,
            password_env,
            software_key_env,
        }]
    }

    fn sync_snapshot(
        &mut self,
        installed: Vec<InstalledPluginRow>,
        catalog: Vec<PluginCatalogEntry>,
    ) {
        self.installed = installed;
        self.catalog = catalog;

        let Some(selected_id) = self.selected_plugin_id.as_deref() else {
            return;
        };
        if let Some(row) = self.installed.iter().find(|row| row.id == selected_id) {
            let preserve_dirty = self
                .settings_draft
                .as_ref()
                .is_some_and(|draft| draft.dirty);
            if !preserve_dirty {
                self.settings_draft = Some(PluginSettingsDraft::from_row(row));
            }
        } else {
            self.selected_plugin_id = None;
            self.settings_draft = None;
        }
    }
}

/// Stateless [`crate::Model`] adapter for [`PluginsState`].
pub struct PluginsModel;

impl crate::Model for PluginsModel {
    type State = PluginsState;
    type Intent = PluginsIntent;
    type Effects = Vec<PluginsEffect>;

    fn update(state: &mut Self::State, intent: Self::Intent) -> Self::Effects {
        state.update(intent)
    }
}

fn parse_hosts(raw: &str) -> Vec<String> {
    raw.split(['\n', ',', ';'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect()
}

/// Validate that a non-empty credential field names an environment variable
/// (`[A-Za-z_][A-Za-z0-9_]*`) rather than a raw password or secret value.
fn validate_env_var_name(field: &str, value: &str) -> Result<(), ModelError> {
    if value.is_empty() {
        return Ok(());
    }
    let mut bytes = value.bytes();
    let first = bytes.next().unwrap_or_default();
    let valid_first = first.is_ascii_alphabetic() || first == b'_';
    let valid_rest = bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if valid_first && valid_rest {
        Ok(())
    } else {
        Err(ModelError::invalid(format!(
            "{field} must be an environment variable name (A-Z, a-z, 0-9, _), not a raw secret."
        )))
    }
}

#[cfg(test)]
#[path = "plugins_tests.rs"]
mod tests;
