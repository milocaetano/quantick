use super::*;
use quantick_control_host::authority::{ANNOTATE_EFFECT_ID, CAPABILITY_VERSION, TRADE_EFFECT_ID};
use quantick_control_wire::attention::MARK_CAPABILITY_ID;
use unreached::Unreached;

#[path = "standard/admission_tests.rs"]
mod admission;
#[path = "standard/capability_ids_tests.rs"]
mod capability_ids;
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

/// Every row carries the four facts a caller needs before it can invoke a
/// capability.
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
