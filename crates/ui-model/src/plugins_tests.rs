use quantick_sources::plugin::{PluginCapabilityKind, PluginDataMode};
use quantick_sources::plugin_catalog::PluginCatalogEntry;

use super::*;
use crate::Model as _;

fn catalog_entry(
    id: &str,
    name: &str,
    short_name: &str,
    description: &str,
    symbols: &[&str],
) -> PluginCatalogEntry {
    PluginCatalogEntry {
        id: id.to_string(),
        name: name.to_string(),
        short_name: short_name.to_string(),
        chip: short_name.chars().next().unwrap_or('P'),
        version: "0.1.0".to_string(),
        description: description.to_string(),
        capabilities: vec![PluginCapabilityKind::MarketData],
        bridged: false,
        default_symbols: symbols.iter().map(|s| (*s).to_string()).collect(),
        homepage: None,
    }
}

fn installed_row(id: &str, enabled: bool) -> InstalledPluginRow {
    InstalledPluginRow {
        id: id.to_string(),
        name: format!("{id} feed"),
        short_name: "PLG".to_string(),
        version: "0.1.0".to_string(),
        enabled,
        status: if enabled {
            PluginRuntimeStatus::Connected
        } else {
            PluginRuntimeStatus::Stopped
        },
        data_mode: PluginDataMode::Realtime,
        default_symbols: vec!["WINZ26".to_string()],
        hosts: vec!["datafeed1.example.com:81".to_string()],
        username_env: "PLUGIN_USER".to_string(),
        password_env: "PLUGIN_PASS".to_string(),
        software_key_env: Some("PLUGIN_KEY".to_string()),
    }
}

fn seeded_state() -> PluginsState {
    let mut state = PluginsState::default();
    let catalog = vec![
        catalog_entry(
            "cedro-b3",
            "Cedro Crystal Data",
            "CED",
            "B3 equities and index futures via Crystal Data Feed.",
            &["WINZ26", "WDOZ26", "PETR4"],
        ),
        catalog_entry(
            "mt5-bridge",
            "MetaTrader 5 Bridge",
            "MT5",
            "Local MetaTrader 5 terminal bridge.",
            &["XAUUSD", "EURUSD"],
        ),
    ];
    let installed = vec![installed_row("cedro-b3", true)];
    let effects = state.update(PluginsIntent::SyncSnapshot { installed, catalog });
    assert!(effects.is_empty());
    state
}

#[test]
fn open_close_and_tab_switching_emit_expected_catalog_refreshes() {
    let mut state = PluginsState::default();
    assert!(!state.open);
    assert_eq!(state.active_tab, PluginsTab::Installed);

    let effects = PluginsModel::update(&mut state, PluginsIntent::Open);
    assert!(state.open);
    assert_eq!(
        effects,
        vec![PluginsEffect::RefreshCatalog {
            query: String::new()
        }]
    );

    let effects = state.update(PluginsIntent::SelectTab(PluginsTab::Browse));
    assert_eq!(state.active_tab, PluginsTab::Browse);
    assert_eq!(
        effects,
        vec![PluginsEffect::RefreshCatalog {
            query: String::new()
        }]
    );

    let effects = state.update(PluginsIntent::SelectTab(PluginsTab::Installed));
    assert_eq!(state.active_tab, PluginsTab::Installed);
    assert!(effects.is_empty());

    let effects = state.update(PluginsIntent::Close);
    assert!(!state.open);
    assert!(effects.is_empty());
}

#[test]
fn filtered_catalog_matches_fields_case_insensitively() {
    let cases: &[(&str, &str, &[&str])] = &[
        ("empty query returns all", "", &["cedro-b3", "mt5-bridge"]),
        (
            "whitespace query returns all",
            "   ",
            &["cedro-b3", "mt5-bridge"],
        ),
        ("matches id", "CEDRO-B3", &["cedro-b3"]),
        ("matches name", "crystal data", &["cedro-b3"]),
        ("matches short_name", "mt5", &["mt5-bridge"]),
        ("matches description", "equities and index", &["cedro-b3"]),
        ("matches default_symbols", "xauusd", &["mt5-bridge"]),
        ("matches partial symbol", "petr", &["cedro-b3"]),
        ("no match returns empty", "nonexistent", &[]),
    ];

    for &(case, query, expected_ids) in cases {
        let mut state = seeded_state();
        let effects = state.update(PluginsIntent::SetSearchQuery(query.to_string()));
        assert_eq!(
            effects,
            vec![PluginsEffect::RefreshCatalog {
                query: query.to_string()
            }],
            "case '{case}' should emit RefreshCatalog"
        );
        let actual: Vec<&str> = state
            .filtered_catalog()
            .into_iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(actual, expected_ids, "case '{case}'");
    }
}

#[test]
fn install_from_catalog_emits_effect_and_refuses_duplicates_or_invalid_ids() {
    let mut state = seeded_state();
    assert!(state.is_installed("cedro-b3"));
    assert!(!state.is_installed("mt5-bridge"));

    let effects = state.update(PluginsIntent::InstallFromCatalog {
        plugin_id: "mt5-bridge".to_string(),
    });
    assert_eq!(
        effects,
        vec![PluginsEffect::InstallFromCatalog {
            plugin_id: "mt5-bridge".to_string()
        }]
    );
    assert_eq!(state.last_error, None);

    let refusal_cases: &[(&str, &str, &str)] = &[
        ("duplicate install", "cedro-b3", "already installed"),
        ("empty id", "   ", "must not be empty"),
        (
            "unknown catalog id",
            "unknown-feed",
            "not found in the catalog",
        ),
    ];

    for &(case, plugin_id, expected_substr) in refusal_cases {
        let effects = state.update(PluginsIntent::InstallFromCatalog {
            plugin_id: plugin_id.to_string(),
        });
        assert!(effects.is_empty(), "case '{case}' must emit no effects");
        let err = state
            .last_error
            .as_deref()
            .unwrap_or_else(|| panic!("case '{case}' must set last_error"));
        assert!(
            err.contains(expected_substr),
            "case '{case}': expected '{expected_substr}' in '{err}'"
        );
    }
}

#[test]
fn install_from_local_path_trims_valid_path_and_refuses_empty_path() {
    let mut state = seeded_state();

    for &(case, raw_path) in &[("empty", ""), ("whitespace only", "   \t\n ")] {
        state.update(PluginsIntent::SetLocalInstallPath(raw_path.to_string()));
        let effects = state.update(PluginsIntent::InstallFromLocalPath);
        assert!(effects.is_empty(), "case '{case}' must emit no effects");
        assert!(
            state.last_error.is_some(),
            "case '{case}' must set last_error"
        );
    }

    state.update(PluginsIntent::SetLocalInstallPath(
        "  /opt/plugins/custom-feed  ".to_string(),
    ));
    let effects = state.update(PluginsIntent::InstallFromLocalPath);
    assert_eq!(
        effects,
        vec![PluginsEffect::InstallFromPath {
            path: "/opt/plugins/custom-feed".to_string()
        }]
    );
    assert_eq!(state.last_error, None);
}

#[test]
fn enable_disable_restart_and_uninstall_emit_effects_and_validate_membership() {
    let mut state = seeded_state();

    // Already enabled -> no-op.
    assert!(
        state
            .update(PluginsIntent::SetEnabled {
                plugin_id: "cedro-b3".to_string(),
                enabled: true,
            })
            .is_empty()
    );

    // Disable installed plugin -> emits effect.
    assert_eq!(
        state.update(PluginsIntent::SetEnabled {
            plugin_id: "cedro-b3".to_string(),
            enabled: false,
        }),
        vec![PluginsEffect::SetEnabled {
            plugin_id: "cedro-b3".to_string(),
            enabled: false,
        }]
    );

    // Restart installed plugin -> emits effect.
    assert_eq!(
        state.update(PluginsIntent::RestartPlugin {
            plugin_id: "cedro-b3".to_string(),
        }),
        vec![PluginsEffect::RestartPlugin {
            plugin_id: "cedro-b3".to_string(),
        }]
    );

    // Uninstall installed plugin -> emits effect.
    assert_eq!(
        state.update(PluginsIntent::UninstallPlugin {
            plugin_id: "cedro-b3".to_string(),
        }),
        vec![PluginsEffect::UninstallPlugin {
            plugin_id: "cedro-b3".to_string(),
        }]
    );

    // Unknown plugin is refused for all lifecycle intents.
    for intent in [
        PluginsIntent::SetEnabled {
            plugin_id: "missing".to_string(),
            enabled: true,
        },
        PluginsIntent::RestartPlugin {
            plugin_id: "missing".to_string(),
        },
        PluginsIntent::UninstallPlugin {
            plugin_id: "missing".to_string(),
        },
    ] {
        let effects = state.update(intent);
        assert!(effects.is_empty());
        assert!(
            state
                .last_error
                .as_deref()
                .is_some_and(|e| e.contains("not installed"))
        );
    }
}

#[test]
fn settings_draft_saves_parsed_hosts_and_env_var_names() {
    let mut state = seeded_state();
    state.update(PluginsIntent::SelectPlugin(Some("cedro-b3".to_string())));

    let draft = state.settings_draft.as_ref().expect("draft populated");
    assert!(!draft.dirty);
    assert_eq!(draft.hosts_text, "datafeed1.example.com:81");
    assert_eq!(draft.username_env, "PLUGIN_USER");
    assert_eq!(draft.password_env, "PLUGIN_PASS");
    assert_eq!(draft.software_key_env, "PLUGIN_KEY");

    state.update(PluginsIntent::UpdateSettingsDraft {
        hosts_text: " host1.example.com:81 , \n host2.example.com:82 ; ".to_string(),
        username_env: " CEDRO_USER ".to_string(),
        password_env: " CEDRO_PASS ".to_string(),
        software_key_env: "   ".to_string(),
    });
    assert!(state.settings_draft.as_ref().expect("draft").dirty);

    let effects = state.update(PluginsIntent::SaveSettings {
        plugin_id: "cedro-b3".to_string(),
    });
    assert_eq!(
        effects,
        vec![PluginsEffect::SavePluginSettings {
            plugin_id: "cedro-b3".to_string(),
            hosts: vec![
                "host1.example.com:81".to_string(),
                "host2.example.com:82".to_string(),
            ],
            username_env: "CEDRO_USER".to_string(),
            password_env: "CEDRO_PASS".to_string(),
            software_key_env: None,
        }]
    );
    assert!(!state.settings_draft.as_ref().expect("draft").dirty);
    assert_eq!(state.last_error, None);
}

#[test]
fn settings_validation_rejects_empty_hosts_and_raw_secret_values() {
    let cases: &[(&str, &str, &str, &str, &str, &str)] = &[
        (
            "empty hosts",
            "   \n , ; ",
            "CEDRO_USER",
            "CEDRO_PASS",
            "",
            "At least one host is required",
        ),
        (
            "raw password with spaces/symbols",
            "host1:81",
            "CEDRO_USER",
            "my secret!@#",
            "",
            "password_env must be an environment variable name",
        ),
        (
            "username_env with equals sign",
            "host1:81",
            "user=alice",
            "CEDRO_PASS",
            "",
            "username_env must be an environment variable name",
        ),
        (
            "software_key_env starting with digit",
            "host1:81",
            "CEDRO_USER",
            "CEDRO_PASS",
            "123KEY",
            "software_key_env must be an environment variable name",
        ),
    ];

    for &(case, hosts, user, pass, key, expected_err) in cases {
        let mut state = seeded_state();
        state.update(PluginsIntent::SelectPlugin(Some("cedro-b3".to_string())));
        state.update(PluginsIntent::UpdateSettingsDraft {
            hosts_text: hosts.to_string(),
            username_env: user.to_string(),
            password_env: pass.to_string(),
            software_key_env: key.to_string(),
        });
        let effects = state.update(PluginsIntent::SaveSettings {
            plugin_id: "cedro-b3".to_string(),
        });
        assert!(effects.is_empty(), "case '{case}' must emit no effects");
        assert!(
            state.settings_draft.as_ref().expect("draft").dirty,
            "case '{case}' must keep draft dirty"
        );
        let err = state
            .last_error
            .as_deref()
            .unwrap_or_else(|| panic!("case '{case}' must set last_error"));
        assert!(
            err.contains(expected_err),
            "case '{case}': expected '{expected_err}' in '{err}'"
        );
    }

    // Saving without a selected draft fails cleanly.
    let mut state = seeded_state();
    let effects = state.update(PluginsIntent::SaveSettings {
        plugin_id: "cedro-b3".to_string(),
    });
    assert!(effects.is_empty());
    assert!(
        state
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("No settings draft open"))
    );
}

#[test]
fn sync_snapshot_preserves_dirty_draft_and_clears_removed_selection() {
    let mut state = seeded_state();
    state.update(PluginsIntent::SelectPlugin(Some("cedro-b3".to_string())));

    // Clean draft refreshes when host snapshot updates hosts.
    let mut updated_row = installed_row("cedro-b3", true);
    updated_row.hosts = vec!["new-host.example.com:81".to_string()];
    updated_row.status = PluginRuntimeStatus::Attention {
        headline: "Authentication failed".to_string(),
        next_step: "Verify CEDRO_PASS in your environment.".to_string(),
    };
    state.update(PluginsIntent::SyncSnapshot {
        installed: vec![updated_row.clone()],
        catalog: state.catalog.clone(),
    });
    assert_eq!(
        state
            .settings_draft
            .as_ref()
            .expect("refreshed draft")
            .hosts_text,
        "new-host.example.com:81"
    );
    assert_eq!(
        state.selected_plugin().expect("selected").status,
        PluginRuntimeStatus::Attention {
            headline: "Authentication failed".to_string(),
            next_step: "Verify CEDRO_PASS in your environment.".to_string(),
        }
    );

    // Dirty draft is preserved across snapshot updates.
    state.update(PluginsIntent::UpdateSettingsDraft {
        hosts_text: "unsaved.example.com:81".to_string(),
        username_env: "CEDRO_USER".to_string(),
        password_env: "CEDRO_PASS".to_string(),
        software_key_env: String::new(),
    });
    state.update(PluginsIntent::SyncSnapshot {
        installed: vec![updated_row],
        catalog: state.catalog.clone(),
    });
    assert_eq!(
        state
            .settings_draft
            .as_ref()
            .expect("preserved draft")
            .hosts_text,
        "unsaved.example.com:81"
    );

    // Removing the selected plugin clears selection and draft.
    state.update(PluginsIntent::SyncSnapshot {
        installed: Vec::new(),
        catalog: state.catalog.clone(),
    });
    assert_eq!(state.selected_plugin_id, None);
    assert_eq!(state.settings_draft, None);
}

#[test]
fn report_outcome_switches_between_notice_and_error() {
    let mut state = seeded_state();

    state.update(PluginsIntent::ReportOutcome {
        ok: false,
        message: "Failed to unpack plugin archive.".to_string(),
    });
    assert_eq!(
        state.last_error.as_deref(),
        Some("Failed to unpack plugin archive.")
    );
    assert_eq!(state.last_notice, None);

    state.update(PluginsIntent::ReportOutcome {
        ok: true,
        message: "Installed mt5-bridge 0.1.0.".to_string(),
    });
    assert_eq!(
        state.last_notice.as_deref(),
        Some("Installed mt5-bridge 0.1.0.")
    );
    assert_eq!(state.last_error, None);
}
