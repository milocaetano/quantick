//! The retry matrix against the registry it describes.
//!
//! The first two tests are the guard: the committed document is what the
//! generator emits, and the rows agree with the registry. The last two hold
//! the proof column and the rendered columns to it. The guard's own fixtures
//! — [`drift`] handed a table with one thing wrong — are in
//! `retry_matrix/drift_tests.rs`.

use super::{contract, retry_matrix_markdown};
use crate::retry_matrix::{READBACKS, drift};

/// Where the tests that prove the rows live, relative to
/// `crates/control-handlers`: the transport tests, and the owners of the key
/// policy, the grants, the answer the wire refuses and the feed state. A row's
/// proving test must be a function under one of them or under
/// [`HANDLER_PROOFS`].
const PROOF_SOURCES: &[&str] = &[
    "../ui-egui/src/app/tests",
    "../control/src",
    "../control-host/src",
    "../gateway/src",
    "../session/src",
];

/// This crate's sources: a row may name a fake-host test anywhere under them,
/// for a call whose result is decided here.
const HANDLER_PROOFS: &str = "src";

/// The text of every `.rs` file under `directory`.
fn sources_under(directory: &std::path::Path) -> String {
    let mut text = String::new();
    let mut entries: Vec<_> = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()))
        .map(|entry| entry.expect("a readable entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            text.push_str(&sources_under(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            text.push_str(&std::fs::read_to_string(&path).expect("a readable source"));
        }
    }
    text
}

/// The authoritative check, as the capability inventory has: the committed
/// file is what the generator emits today, byte for byte.
#[test]
fn the_committed_retry_matrix_is_what_the_generator_emits() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("crates/control-handlers sits two levels below the workspace root")
        .join("docs/control-plane/retry-matrix.md");
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    assert_eq!(
        committed,
        retry_matrix_markdown(&contract()).expect("the rows agree with the registry"),
        "the committed retry matrix is stale. Regenerate it:\n  \
         cargo run -p quantick-ui-egui -- --dump-retry-matrix > docs/control-plane/retry-matrix.md"
    );
}

/// Every mutable capability has exactly one row, and no row disagrees with
/// the registry — the check the generator itself makes before it renders.
#[test]
fn every_mutable_capability_has_one_row_and_no_row_has_drifted() {
    let contract = contract();
    let findings = drift(READBACKS, contract.capabilities());
    assert!(
        findings.is_empty(),
        "the retry matrix disagrees with the registry:\n{}",
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
    let mutable: std::collections::BTreeSet<&str> = contract
        .registry()
        .capabilities()
        .filter(|descriptor| !descriptor.read_only)
        .map(|descriptor| descriptor.id.as_str())
        .collect();
    assert_eq!(
        READBACKS.len(),
        mutable.len(),
        "one row per mutable capability, whatever its versions"
    );
}

/// Every row names the tests that prove it, and every name is a function in
/// the proof sources or the handler crate — a proof column that could name
/// a deleted test would be a column of claims.
#[test]
fn every_proving_test_is_a_function_in_the_proof_sources() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources: String = (PROOF_SOURCES.iter())
        .map(|directory| sources_under(&manifest.join(directory)))
        .collect();
    sources.push_str(&sources_under(&manifest.join(HANDLER_PROOFS)));
    for row in READBACKS {
        assert!(
            !row.proven_by.is_empty(),
            "{} names no proof",
            row.capability
        );
        for test in row.proven_by {
            assert!(
                sources.contains(&format!("fn {test}(")),
                "the row for {} names `{test}`, which is not a test under {PROOF_SOURCES:?} or {HANDLER_PROOFS}",
                row.capability
            );
        }
    }
}

/// The document carries one row per mutable capability the inventory lists,
/// each with all eight columns filled. The byte comparison above cannot see a
/// renderer that dropped a column, because it compares against itself.
#[test]
fn every_row_carries_policy_enforcement_reach_readback_and_proof() {
    let markdown = retry_matrix_markdown(&contract()).expect("the rows agree with the registry");
    let rows: Vec<&str> = markdown
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect();
    let inventory = super::capability_inventory_markdown(&contract());
    let mutable_in_inventory: std::collections::BTreeSet<&str> = inventory
        .lines()
        .filter(|line| line.starts_with("| `") && line.contains(" | no | "))
        .filter_map(|line| line.split('`').nth(1))
        .collect();
    assert_eq!(rows.len(), mutable_in_inventory.len());
    for row in rows {
        let columns: Vec<&str> = row.trim_matches('|').split('|').collect();
        assert_eq!(columns.len(), 9, "row has the wrong column count: {row}");
        assert!(
            columns[1]
                .split(',')
                .all(|version| version.trim().parse::<u32>().is_ok()),
            "versions are not versions: {row}"
        );
        assert!(
            matches!(columns[2].trim(), "optional" | "forbidden" | "required"),
            "policy is not a policy: {row}"
        );
        for (index, column) in columns.iter().enumerate() {
            assert!(!column.trim().is_empty(), "column {index} is empty: {row}");
        }
        assert!(
            columns[5].trim().starts_with('`'),
            "no readback capability: {row}"
        );
    }
}
