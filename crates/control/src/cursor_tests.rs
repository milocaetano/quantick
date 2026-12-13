use serde_json::json;

use super::*;

fn instance() -> InstanceId {
    InstanceId::from_bytes([1; 16])
}

fn scope() -> SnapshotScopeId {
    SnapshotScopeId::new("fake.rows").unwrap()
}

#[test]
fn revision_locked_cursor_rejects_revision_changes() {
    let instance = instance();
    let scope = scope();
    let query = json!({"symbol": "TEST"});
    let first = PageContext {
        instance_id: &instance,
        scope_id: &scope,
        query: &query,
        consistency_mode: PaginationConsistency::RevisionLocked,
        consistency_revision: WireU64::new(3),
        high_water_position: None,
        resource_id: None,
        resource_available: true,
    };
    let cursor = PageCursor::first(&first, WireU64::new(10)).unwrap();
    let changed = PageContext {
        consistency_revision: WireU64::new(4),
        ..first
    };
    assert_eq!(
        cursor.validate_next(&changed).unwrap_err().code.as_str(),
        codes::PAGE_STALE
    );
}
