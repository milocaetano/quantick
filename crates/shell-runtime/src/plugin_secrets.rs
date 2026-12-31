//! What a start of a plugin's process is handed: the saved settings of
//! `quantick_stores::plugin_settings` and the secrets of the system's store.

use quantick_platform::credentials::{self, CredentialError};
use quantick_sources::plugin::Secret;
use quantick_stores::StoreError;
use quantick_stores::plugin_settings::{SecretVault, child_settings};

/// The system's credential store.
struct SystemStore;

impl SecretVault for SystemStore {
    fn read(&self, name: &str) -> Result<Option<Secret>, StoreError> {
        match credentials::read(name) {
            Ok(held) => Ok(held.map(Secret::new)),
            // No store: nothing was ever saved in one.
            Err(CredentialError::Unsupported) => Ok(None),
            Err(error) => Err(StoreError::invalid(error.to_string())),
        }
    }
}

/// Have every start of a plugin's process handed its settings.
pub(crate) fn install() {
    quantick_feed::set_plugin_child_settings(Box::new(|manifest, data_dir, install_dir| {
        let inherited = |name: &str| std::env::var(name).ok();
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
