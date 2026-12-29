#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Every hand-declared wire type, sampled from its own published JSON Schema: the
//! schema accepts what the type reads, the type writes what the schema
//! accepts, and writing what was read back is a fixed point. A type that serde
//! only reads must read what its schema accepts.
//!
//! `common/catalog.rs` names each type once, and a type missing there fails
//! here. The types `define_capability!` declares run the same checks from the
//! block itself.

#[path = "common/catalog.rs"]
mod catalog;
mod common;

use std::collections::BTreeSet;
use std::path::Path;

use common::{CASES, Choices, choices};
use proptest::prelude::*;

/// Run every check on one set of choices and name each type that fails.
fn failures(choices: &[u8]) -> Vec<String> {
    let mut failed = Vec::new();
    for entry in catalog::types() {
        let choices = Choices::new(choices.to_vec());
        let outcome = std::panic::catch_unwind(|| (entry.check)(choices));
        if let Err(cause) = outcome {
            let said = cause
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| cause.downcast_ref::<&str>().map(|said| (*said).to_owned()))
                .unwrap_or_default();
            failed.push(format!("{}: {said}", entry.name));
        }
    }
    failed
}

#[test]
fn the_smallest_sample_of_every_wire_type_round_trips() {
    let failed = failures(&[]);
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// Adds `family::Type` for each `pub` type under `dir` whose derive names
/// `JsonSchema`; `family` is the module directly under `src`.
fn collect_declared(dir: &Path, family: Option<&str>, found: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let stem = path.file_stem().unwrap().to_str().unwrap();
        let family = family.unwrap_or(stem);
        if path.is_dir() {
            collect_declared(&path, Some(family), found);
            continue;
        }
        if stem.ends_with("_tests") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        for item in source.split("#[derive(").skip(1) {
            let (derives, rest) = item.split_once(")]").unwrap();
            if !derives.contains("JsonSchema") {
                continue;
            }
            let item = rest
                .lines()
                .map(str::trim_start)
                .find(|line| {
                    ["pub", "struct ", "enum "]
                        .iter()
                        .any(|word| line.starts_with(word))
                })
                .unwrap();
            let public = item
                .strip_prefix("pub struct ")
                .or_else(|| item.strip_prefix("pub enum "));
            let name: String = public
                .unwrap_or_default()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            // Empty for a private type and for the macro's own `$input`.
            if !name.is_empty() {
                found.insert(format!("{family}::{name}"));
            }
        }
    }
}

#[test]
fn every_hand_declared_type_is_listed() {
    let mut declared = BTreeSet::new();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    collect_declared(&source, None, &mut declared);
    assert!(
        declared.contains("chart::ChartSnapshot"),
        "the scan found no types"
    );
    let listed: BTreeSet<_> = catalog::types()
        .map(|entry| entry.name.to_owned())
        .collect();
    let missing: Vec<_> = declared.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "add to tests/common/catalog.rs: {missing:?}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// Whichever variants, optional fields and sizes the choices pick.
    #[test]
    fn any_sample_of_every_wire_type_round_trips(choices in choices()) {
        let failed = failures(&choices);
        prop_assert!(failed.is_empty(), "{} failed:\n{}", failed.len(), failed.join("\n"));
    }
}
