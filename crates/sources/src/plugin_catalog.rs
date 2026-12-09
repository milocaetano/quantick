//! Headless provider plugin catalog port.
//!
//! Defines the [`PluginCatalogSource`] trait and [`PluginCatalogEntry`] so
//! today's offline local catalog and a future remote registry share one
//! contract without pulling network or filesystem I/O into `quantick-sources`.

use serde::{Deserialize, Serialize};

use crate::plugin::{PluginCapabilityKind, PluginManifest};

/// Summary of an available provider plugin shown in discovery surfaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCatalogEntry {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub chip: char,
    pub version: String,
    pub description: String,
    #[serde(default)]
    pub capabilities: Vec<PluginCapabilityKind>,
    #[serde(default)]
    pub bridged: bool,
    #[serde(default)]
    pub default_symbols: Vec<String>,
    #[serde(default)]
    pub homepage: Option<String>,
}

impl From<&PluginManifest> for PluginCatalogEntry {
    fn from(manifest: &PluginManifest) -> Self {
        Self {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            short_name: manifest.short_name.clone(),
            chip: manifest.chip,
            version: manifest.version.clone(),
            description: manifest.description.clone(),
            capabilities: manifest.capabilities.clone(),
            bridged: manifest.bridged,
            default_symbols: manifest.default_symbols.clone(),
            homepage: None,
        }
    }
}

/// Port for searching and describing available provider plugins.
///
/// Implemented by offline local-manifest catalogs today and future remote
/// registries later, keeping discovery callers independent of transport.
pub trait PluginCatalogSource {
    /// Return catalog entries matching `query` (empty query returns all).
    fn search(&self, query: &str) -> Vec<PluginCatalogEntry>;

    /// Look up a single plugin entry by its exact kebab-case `id`.
    fn describe(&self, id: &str) -> Option<PluginCatalogEntry>;
}

/// In-memory [`PluginCatalogSource`] backed by a static list of entries.
#[derive(Debug, Clone, Default)]
pub struct StaticPluginCatalog {
    entries: Vec<PluginCatalogEntry>,
}

impl StaticPluginCatalog {
    /// Build a catalog from a pre-loaded list of entries.
    #[must_use]
    pub fn new(entries: Vec<PluginCatalogEntry>) -> Self {
        Self { entries }
    }
}

impl PluginCatalogSource for StaticPluginCatalog {
    fn search(&self, query: &str) -> Vec<PluginCatalogEntry> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return self.entries.clone();
        }
        self.entries
            .iter()
            .filter(|entry| {
                entry.id.to_ascii_lowercase().contains(&needle)
                    || entry.name.to_ascii_lowercase().contains(&needle)
                    || entry.short_name.to_ascii_lowercase().contains(&needle)
                    || entry.description.to_ascii_lowercase().contains(&needle)
            })
            .cloned()
            .collect()
    }

    fn describe(&self, id: &str) -> Option<PluginCatalogEntry> {
        self.entries.iter().find(|entry| entry.id == id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_catalog() -> StaticPluginCatalog {
        StaticPluginCatalog::new(vec![
            PluginCatalogEntry {
                id: "cedro-b3".to_string(),
                name: "Cedro Crystal Data".to_string(),
                short_name: "CED".to_string(),
                chip: 'C',
                version: "0.1.0".to_string(),
                description: "B3 equities and futures via Cedro.".to_string(),
                capabilities: vec![PluginCapabilityKind::MarketData],
                bridged: false,
                default_symbols: vec!["WINZ26".to_string()],
                homepage: None,
            },
            PluginCatalogEntry {
                id: "mt5-plugin".to_string(),
                name: "MetaTrader 5 Plugin".to_string(),
                short_name: "MT5".to_string(),
                chip: '5',
                version: "0.1.0".to_string(),
                description: "Local MetaTrader 5 terminal bridge.".to_string(),
                capabilities: vec![
                    PluginCapabilityKind::MarketData,
                    PluginCapabilityKind::Execution,
                ],
                bridged: true,
                default_symbols: vec!["XAUUSD".to_string()],
                homepage: None,
            },
        ])
    }

    #[test]
    fn static_catalog_searches_and_describes_entries() {
        let catalog = sample_catalog();
        assert_eq!(catalog.search("").len(), 2);
        assert_eq!(catalog.search("cedro").len(), 1);
        assert_eq!(catalog.search("MT5")[0].id, "mt5-plugin");
        assert!(catalog.search("nonexistent").is_empty());

        let cedro = catalog.describe("cedro-b3").expect("cedro entry");
        assert_eq!(cedro.chip, 'C');
        assert_eq!(catalog.describe("unknown"), None);
    }
}
