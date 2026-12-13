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
