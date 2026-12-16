//! The committed observer schemas and capability catalog under
//! `schemas/control`, against the standard registry that serves them.

use crate::observer::OBSERVER_PROFILE_ID;
use serde_json::{Value, json};

/// The committed capability catalog, derived from the standard registry.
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

/// How a stale observer snapshot is rewritten: asked for by name, never read
/// from the environment.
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

/// The capability catalog as committed, and every file it references: the
/// registered documents, then one per call schema none of them carries.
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
    let mut registered = std::collections::BTreeSet::new();
    for name in documents
        .iter()
        .map(|(file_name, _)| file_name.as_str())
        .chain(
            quantick_control::schema_catalog::public_schema_documents()
                .iter()
                .map(|document| document.file_name),
        )
    {
        assert!(
            registered.insert(name.to_owned()),
            "duplicate schema {name}"
        );
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("schemas/control");
    if update {
        std::fs::create_dir_all(&root).unwrap();
    }
    for (file_name, schema) in documents {
        quantick_control::schema::validate_schema(&schema)
            .unwrap_or_else(|error| panic!("{file_name} is invalid: {error}"));
        let json = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
        assert!(
            !json.to_ascii_lowercase().contains("egui"),
            "{file_name} leaks a UI implementation type"
        );
        let path = root.join(&file_name);
        if update {
            std::fs::write(&path, &json).unwrap();
        }
        let committed = std::fs::read_to_string(&path).unwrap_or_else(|error| {
                panic!(
                    "read {} ({error}); regenerate observer schemas with `{REGENERATE_OBSERVER_SCHEMAS}`",
                    path.display()
                )
            });
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap(),
            serde_json::from_str::<serde_json::Value>(&committed).unwrap(),
            "regenerate and review {file_name}"
        );
    }
    // Both registries share this directory. Compare names so additions need
    // no counter edit, while missing documents and unregistered files fail.
    // A per-call file is named after its call's id and version, so a renamed
    // or retired call leaves one behind: regenerating removes it.
    let committed = || -> std::collections::BTreeSet<String> {
        std::fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".schema.json"))
            .collect()
    };
    if update {
        for stale in committed().difference(&registered) {
            std::fs::remove_file(root.join(stale)).unwrap();
        }
    }
    let committed = committed();
    let missing: Vec<_> = registered.difference(&committed).collect();
    let unregistered: Vec<_> = committed.difference(&registered).collect();
    assert!(
        missing.is_empty() && unregistered.is_empty(),
        "schema registry differs from disk: missing {missing:?}, unregistered {unregistered:?}; regenerate observer schemas with `{REGENERATE_OBSERVER_SCHEMAS}`"
    );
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

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("schemas/control");
    let path = root.join("observer-capability-catalog-v1.json");
    // Every schema is committed as its own file and referenced, not copied.
    let (catalog, _) = folded_catalog();
    assert_schemas_are_referenced(&catalog, &root, "generated");
    let json = format!("{}\n", serde_json::to_string_pretty(&catalog).unwrap());
    if update {
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&path, &json).unwrap();
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "read {} ({error}); regenerate observer schemas with `{REGENERATE_OBSERVER_SCHEMAS}`",
            path.display()
        )
    });
    let committed = serde_json::from_str::<serde_json::Value>(&committed).unwrap();
    assert_schemas_are_referenced(&committed, &root, "committed");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&json).unwrap(),
        committed,
        "regenerate and review {}",
        path.display()
    );
}

/// No capability in `catalog` inlines its input or result schema: each is a
/// reference to a file committed beside the catalog.
fn assert_schemas_are_referenced(catalog: &serde_json::Value, root: &std::path::Path, which: &str) {
    for capability in catalog["capabilities"].as_array().unwrap() {
        for (field, _) in crate::schema_documents::REFERENCED_SCHEMA_FIELDS {
            let Some(schema) = capability.get(field) else {
                continue;
            };
            let file_name = schema["$ref"].as_str().unwrap_or_else(|| {
                panic!(
                    "the {which} catalog inlines {}'s {field}; regenerate observer schemas with `{REGENERATE_OBSERVER_SCHEMAS}`",
                    capability["id"]
                )
            });
            assert!(
                root.join(file_name).is_file(),
                "the {which} catalog references {file_name} for {}'s {field}, which is not committed; regenerate observer schemas with `{REGENERATE_OBSERVER_SCHEMAS}`",
                capability["id"]
            );
        }
    }
}
