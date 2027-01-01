//! Who downloads a provider's replay days. Looked up when a request starts,
//! from the plugin folders and switches as saved then, so one turned off or
//! updated while the app is open answers as it stands.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use quantick_feed::replay_download::{DownloadError, Lookup, ManifestSource, SessionSource};
use quantick_sources::config::{PluginVenueSettings, provider_manifest};
use quantick_stores::plugins::PluginRegistry;

/// The app's [`Lookup`]. `grants` holds the hash a plugin's program must have;
/// the config that says it is read at launch only.
#[must_use]
pub fn lookup(grants: &BTreeMap<String, PluginVenueSettings>) -> Lookup {
    let grants = grants.clone();
    let shelf = crate::paper_home::shelf_dir();
    Box::new(move |provider| {
        let root = quantick_stores::plugins::root();
        source(provider, root, &grants, shelf.as_deref())
    })
}

/// Who answers for `provider`: the enabled plugin of that id, else the first
/// listing such a feed, else the provider built in.
fn source(
    provider: &str,
    root: Option<&Path>,
    grants: &BTreeMap<String, PluginVenueSettings>,
    shelf: Option<&Path>,
) -> Result<Box<dyn SessionSource>, DownloadError> {
    // With no data folder, only what ships is found.
    let registry = PluginRegistry::discover(root.unwrap_or(&PathBuf::new()));
    let every = registry.installed().iter();
    let answering: Vec<_> = every.filter(|one| one.manifest.answers(provider)).collect();
    let on = || answering.iter().filter(|one| one.enabled);
    let own = on().find(|one| one.manifest.id == provider);
    let found = own.or_else(|| on().next());
    if !registry.is_on(provider) || found.is_none() && !answering.is_empty() {
        let plugin = found.or(answering.first());
        let manifest = plugin.map_or_else(|| provider_manifest(provider), |one| &one.manifest);
        return Err(DownloadError::TurnedOff(manifest.name.clone()));
    }
    let Some(plugin) = found else {
        return Ok(Box::new(ManifestSource::new(
            provider_manifest(provider),
            shelf,
        )));
    };
    let grant = grants.get(&plugin.manifest.id);
    Ok(Box::new(ManifestSource::installed(
        plugin.manifest.clone(),
        plugin.install_dir.clone(),
        grant.and_then(|grant| grant.binary_sha256.clone()),
    )))
}

#[cfg(test)]
#[path = "replay_source_tests.rs"]
mod tests;
