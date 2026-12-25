//! The observer schemas and capability catalog the standard registry serves.
//! They are produced on demand, not committed; the few files under
//! `schemas/control` the MCP adapter embeds must equal what is generated.

use crate::observer::OBSERVER_PROFILE_ID;
use serde_json::{Value, json};

/// The capability catalog, derived from the standard registry.
fn capability_catalog() -> Value {
    let contract = super::contract();
    let default_scopes = contract.default_grant();
    let description = contract.describe(
        quantick_control::id::InstanceId::from_bytes([0; 16]),
        quantick_control::id::ProfileId::new(OBSERVER_PROFILE_ID)
            .expect("static observer profile is valid"),
        default_scopes.clone(),
        quantick_control::handshake::ProtocolLimits::default(),
    );
    json!({
        "catalog_version": 1,
        "profile_id": OBSERVER_PROFILE_ID,
        "default_scopes": default_scopes,
        "modules": description.modules,
        "profiles": description.profiles,
        "permissions": description.permissions,
        "capabilities": description.capabilities,
        "snapshot_scopes": description.snapshot_scopes,
    })
}

/// How the observer schemas and catalog are written to `schemas/control` on
/// demand: asked for by name, never read from the environment.
const REGENERATE_OBSERVER_SCHEMAS: &str =
    "cargo test -p quantick-control-handlers -- --ignored regenerate_observer_schemas";

#[test]
#[ignore = "rewrites schemas/control; run by name to regenerate"]
fn regenerate_observer_schemas() {
    observer_schemas(true);
    observer_catalog(true);
}

#[test]
fn observer_schemas_are_versioned_valid_and_ui_framework_free() {
    observer_schemas(false);
}

/// The capability catalog as written on demand, and every file it references:
/// the registered documents, then one per call schema none of them carries.
pub(super) fn folded_catalog() -> (serde_json::Value, Vec<(String, serde_json::Value)>) {
    let mut catalog = capability_catalog();
    let mut documents: Vec<_> = crate::schema_documents::documents()
        .into_iter()
        .map(|document| (document.file_name.to_owned(), document.schema))
        .collect();
    let calls = crate::schema_documents::fold_schema_refs(
        &mut catalog,
        documents
            .iter()
            .map(|(file_name, schema)| (file_name.as_str(), schema)),
    )
    .unwrap_or_else(|error| panic!("the catalog cannot be committed as files: {error:?}"));
    documents.extend(calls.into_iter().map(|call| (call.file_name, call.schema)));
    (catalog, documents)
}

fn observer_schemas(update: bool) {
    let (_, documents) = folded_catalog();
    let public: std::collections::BTreeSet<String> =
        quantick_control::schema_catalog::public_schema_documents()
            .iter()
            .map(|document| document.file_name.to_owned())
            .collect();
    let mut registered = std::collections::BTreeSet::new();
    for name in documents
        .iter()
        .map(|(file_name, _)| file_name.as_str())
        .chain(public.iter().map(String::as_str))
    {
        assert!(
            registered.insert(name.to_owned()),
            "duplicate schema {name}"
        );
    }
    let root = schema_dir();
    if update {
        std::fs::create_dir_all(&root).unwrap();
    }
    let mut generated = std::collections::BTreeMap::new();
    for (file_name, schema) in documents {
        quantick_control::schema::validate_schema(&schema)
            .unwrap_or_else(|error| panic!("{file_name} is invalid: {error}"));
        let json = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
        assert!(
            !json.to_ascii_lowercase().contains("egui"),
            "{file_name} leaks a UI implementation type"
        );
        if update {
            std::fs::write(root.join(&file_name), &json).unwrap();
        }
        generated.insert(file_name, schema);
    }
    // The documents the MCP adapter embeds are the only per-call ones
    // committed; each must be what the registry generates now.
    let adapter = std::fs::read_to_string(root.join("../../crates/mcp/src/tools.rs")).unwrap();
    for file_name in adapter
        .split("schemas/control/")
        .skip(1)
        .filter_map(|tail| tail.split('"').next())
        .filter(|file_name| file_name.ends_with(".schema.json") && !public.contains(*file_name))
    {
        let schema = generated.get(file_name).unwrap_or_else(|| {
            panic!("the MCP adapter embeds {file_name}, which the registry no longer generates")
        });
        let committed = std::fs::read_to_string(root.join(file_name)).unwrap();
        assert_eq!(
            schema,
            &serde_json::from_str::<serde_json::Value>(&committed).unwrap(),
            "schemas/control/{file_name} is stale; regenerate with `{REGENERATE_OBSERVER_SCHEMAS}`"
        );
    }
}

/// The control plane is how an operator without a mouse tells "this chart is
/// still arriving" from "this is all there is": `opening_slices_remaining` in
/// the feed-status snapshot. The served schema carries it, and carries it as
/// optional, because it is absent whenever nothing is filling.
#[test]
fn the_fill_progress_is_on_the_wire_and_is_optional() {
    let (_, documents) = folded_catalog();
    let (_, schema) = documents
        .iter()
        .find(|(file_name, _)| file_name == "observer-feed-status-v1.schema.json")
        .expect("the feed-status scope is served");
    let schema = schema.to_string();
    assert!(
        schema.contains("\"opening_slices_remaining\""),
        "the feed-status schema does not carry the opening fill's progress"
    );
    // In no `required` array of any definition: a snapshot taken while
    // nothing is filling, the steady state, would fail its own schema.
    let required_anywhere = schema
        .match_indices("\"required\"")
        .filter_map(|(at, _)| schema[at..].split(']').next())
        .any(|block| block.contains("opening_slices_remaining"));
    assert!(!required_anywhere, "the field is marked required somewhere");
}

fn schema_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("schemas/control")
}

#[test]
fn observer_capability_catalog_is_registry_derived_and_versioned() {
    observer_catalog(false);
}

fn observer_catalog(update: bool) {
    let catalog = capability_catalog();
    assert_eq!(catalog["catalog_version"], 1);
    assert_eq!(catalog["profile_id"], "observer");
    let capabilities = catalog["capabilities"].as_array().unwrap();
    // Every observe-effect capability is read-only; everything else is an
    // action of a write tier — discoverable to any client, reachable only
    // under a profile the trader granted.
    //
    // The list of write tiers is named rather than open on purpose. A
    // capability arriving under an effect nobody added here is a capability
    // whose consent text nobody wrote, and the trader has no surface on
    // which to find it. Adding an effect is a deliberate act, and this is
    // where it is acknowledged.
    for capability in capabilities {
        if capability["effect"] == "observe" {
            assert_eq!(capability["read_only"], true, "{}", capability["id"]);
        } else {
            assert!(
                capability["effect"] == "annotate"
                        || capability["effect"] == quantick_control_host::authority::STRATEGY_PROVIDER_EFFECT_ID
                        || capability["effect"] == "notify"
                        || capability["effect"] == "cockpit"
                        // Acknowledged deliberately, as the paragraph above
                        // asks: the one effect in this contract that permits
                        // destruction. Its consent text is the
                        // `cockpit.recover` permission descriptor, which says
                        // in the trader's words that it closes an open paper
                        // position and disarms every strategy, and which is
                        // marked sensitive so it is off until ticked.
                        || capability["effect"] == "cockpit.recover"
                        // The same shape for deleting a journal session: its
                        // consent text is the `cockpit.journal.delete`
                        // permission, sensitive and off until ticked.
                        || capability["effect"] == "cockpit.journal.delete"
                        // Permanent alert removal has its own sensitive consent.
                        || capability["effect"] == "cockpit.alert.delete"
                        || capability["effect"] == "cockpit.indicators"
                        // The trade tier. Discoverable like the rest, and
                        // reachable by nothing a trader can currently grant:
                        // its permission's only ceiling is the `trader`
                        // profile, which the access panel does not offer.
                        || capability["effect"] == "trade",
                "{} has an unexpected effect {}",
                capability["id"],
                capability["effect"]
            );
            assert_eq!(capability["read_only"], false, "{}", capability["id"]);
        }
    }

    // Every schema is its own file, referenced rather than copied.
    let (catalog, documents) = folded_catalog();
    let files: std::collections::BTreeSet<&str> = documents
        .iter()
        .map(|(file_name, _)| file_name.as_str())
        .collect();
    assert_schemas_are_referenced(&catalog, &files);
    if update {
        let json = format!("{}\n", serde_json::to_string_pretty(&catalog).unwrap());
        let root = schema_dir();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("observer-capability-catalog-v1.json"), json).unwrap();
    }
}

/// No capability in `catalog` inlines its input or result schema: each is a
/// reference to a file generated beside the catalog.
fn assert_schemas_are_referenced(
    catalog: &serde_json::Value,
    files: &std::collections::BTreeSet<&str>,
) {
    for capability in catalog["capabilities"].as_array().unwrap() {
        for (field, _) in crate::schema_documents::REFERENCED_SCHEMA_FIELDS {
            let Some(schema) = capability.get(field) else {
                continue;
            };
            let file_name = schema["$ref"]
                .as_str()
                .unwrap_or_else(|| panic!("the catalog inlines {}'s {field}", capability["id"]));
            assert!(
                files.contains(file_name),
                "the catalog references {file_name} for {}'s {field}, which is not generated",
                capability["id"]
            );
        }
    }
}
