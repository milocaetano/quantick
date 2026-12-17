use super::*;
use quantick_control_host::authority::{ANNOTATE_EFFECT_ID, CAPABILITY_VERSION, TRADE_EFFECT_ID};
use quantick_control_wire::attention::MARK_CAPABILITY_ID;
use unreached::Unreached;

#[path = "standard/contract_tests.rs"]
mod contract_tests;
#[path = "published_schema_compatibility_tests.rs"]
mod published_schema_compatibility;
#[path = "standard/retry_matrix_tests.rs"]
mod retry_matrix;
#[path = "standard/schemas_tests.rs"]
mod schemas;
#[path = "standard/unreached_tests.rs"]
mod unreached;

/// The standard contract over a host no code reaches: what every check here
/// reads, since its descriptors and schemas are the window's.
fn contract() -> ObserverContract<Unreached, Unreached> {
    standard_contract::<Unreached, Unreached, Unreached>(Arc::new(NoClock))
        .expect("the registry builds")
}

struct NoClock;
impl HostClock for NoClock {
    fn unix_ms(&self) -> i64 {
        0
    }
    fn monotonic(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

/// The standard actions carry the moved families, behind the effects and permissions the contract names.
#[test]
fn the_standard_actions_still_carry_the_moved_families() {
    let registry = standard_actions::<Unreached, Unreached>(false).unwrap();
    let mark = registry
        .lookup(MARK_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    assert_eq!(mark.descriptor.effect.as_str(), ANNOTATE_EFFECT_ID);
    assert!(
        mark.descriptor
            .required_permissions
            .iter()
            .any(|permission| {
                permission.as_str()
                    == quantick_control_host::authority::ANNOTATE_ATTENTION_PERMISSION_ID
            })
    );
    for id in [
        crate::trade::PLACE_CAPABILITY_ID,
        crate::trade::BRACKET_CAPABILITY_ID,
        crate::trade::CANCEL_CAPABILITY_ID,
    ] {
        let action = registry
            .lookup(id, CAPABILITY_VERSION)
            .unwrap_or_else(|| panic!("{id} is registered"));
        assert_eq!(action.descriptor.effect.as_str(), TRADE_EFFECT_ID);
        assert!(!action.descriptor.read_only);
        assert!(
            action
                .descriptor
                .required_permissions
                .iter()
                .any(|permission| { permission.as_str() == crate::trade::TRADE_PERMISSION_ID })
        );
    }
    let cancel = registry
        .lookup(crate::trade::CANCEL_CAPABILITY_ID, 1)
        .unwrap();
    assert!(!cancel.descriptor.destructive && cancel.descriptor.risk_reducing);
}

/// The authoritative check: the committed file is what this generator
/// emits today, byte for byte, against the real registry.
///
/// `crates/guards` cannot make this comparison — it has no dependencies
/// and therefore no registry — so it compares identifier sets textually
/// instead. That catches the common mistake in one second; this catches
/// every mistake, including a permission added to a capability that
/// already had a row, which moves no identifier and so is invisible to a
/// set comparison.
#[test]
fn the_committed_inventory_is_what_the_generator_emits() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("crates/control-handlers sits two levels below the workspace root")
        .join("docs/control-plane/capability-inventory.md");
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    assert_eq!(
        committed,
        capability_inventory_markdown(&contract()),
        "the committed capability inventory is stale. Regenerate it:\n  \
             cargo run -p quantick-ui-egui -- --dump-capability-inventory > \
             docs/control-plane/capability-inventory.md"
    );
}

/// Every row carries the four facts a caller needs before it can invoke a
/// capability. A generator that silently dropped a column would still pass
/// the byte comparison above, because that test regenerates the file it is
/// comparing against.
#[test]
fn every_row_carries_identifier_version_module_and_permissions() {
    let markdown = capability_inventory_markdown(&contract());
    let rows: Vec<&str> = markdown
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect();
    assert!(!rows.is_empty(), "the inventory rendered no capabilities");
    for row in rows {
        let columns: Vec<&str> = row.trim_matches('|').split('|').collect();
        assert_eq!(columns.len(), 5, "row has the wrong column count: {row}");
        assert!(columns[0].trim().starts_with('`'), "no identifier: {row}");
        assert!(
            columns[1].trim().parse::<u32>().is_ok(),
            "version is not a number: {row}"
        );
        assert!(columns[2].trim().starts_with('`'), "no module: {row}");
        assert!(
            matches!(columns[3].trim(), "yes" | "no"),
            "read-only is not a yes/no: {row}"
        );
    }
}
