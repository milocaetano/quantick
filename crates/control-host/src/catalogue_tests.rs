use std::sync::Arc;

use quantick_control::registry::{DefaultGrant, ModuleDescriptor};
use schemars::JsonSchema;
use serde::Serialize;

use super::*;
use crate::clock::HostClock;

struct NoClock;

impl HostClock for NoClock {
    fn unix_ms(&self) -> i64 {
        0
    }

    fn monotonic(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

#[derive(Serialize, JsonSchema)]
struct Empty {}

/// A registry with one module and a scope per `(id, permission)` pair.
fn projections(scopes: &[(&str, &str)]) -> ProjectionRegistry<()> {
    let mut registry = ProjectionRegistry::new(Arc::new(NoClock));
    registry
        .register_module(
            ModuleDescriptor {
                id: ModuleId::new("quote").unwrap(),
                title: "Quote".to_owned(),
                description: "Test scopes.".to_owned(),
            },
            |_: &()| 0_u8,
        )
        .unwrap();
    for (id, permission) in scopes {
        registry
            .register_scope(
                SnapshotScopeId::new(*id).unwrap(),
                ModuleId::new("quote").unwrap(),
                1,
                "Scope",
                "A test scope.",
                &[permission],
                |_: &(), _| Empty {},
            )
            .unwrap();
    }
    registry
}

fn permission(id: &str) -> PermissionDescriptor {
    PermissionDescriptor {
        id: PermissionId::new(id).unwrap(),
        label: id.to_owned(),
        description: "A test permission.".to_owned(),
        sensitive: false,
        default_grant: DefaultGrant::Granted,
        profile_ceilings: BTreeSet::new(),
    }
}

#[test]
fn the_catalogue_is_sorted_by_scope_id_and_maps_each_scope_to_its_permissions() {
    let known = [permission("observe"), permission("observe.paper")];
    let (scope_permissions, scopes) = snapshot_scope_catalogue(
        &projections(&[("quote.last", "observe.paper"), ("quote.bid", "observe")]),
        &known,
    )
    .unwrap();
    let ids: Vec<_> = scopes.iter().map(|scope| scope.id.as_str()).collect();
    assert_eq!(ids, ["quote.bid", "quote.last"]);
    assert_eq!(
        scope_permissions[&SnapshotScopeId::new("quote.last").unwrap()],
        BTreeSet::from([PermissionId::new("observe.paper").unwrap()])
    );
}

#[test]
fn a_scope_naming_an_unknown_permission_is_refused() {
    let error = snapshot_scope_catalogue(
        &projections(&[("quote.bid", "observe.nothing")]),
        &[permission("observe")],
    )
    .unwrap_err();
    assert!(matches!(
        error,
        RegistryError::Unknown {
            kind: "permission",
            ..
        }
    ));
}

#[test]
fn a_grant_reads_only_the_scopes_it_covers() {
    let known = [permission("observe"), permission("observe.paper")];
    let (_, scopes) = snapshot_scope_catalogue(
        &projections(&[("quote.last", "observe.paper"), ("quote.bid", "observe")]),
        &known,
    )
    .unwrap();
    let grant = BTreeSet::from([PermissionId::new("observe").unwrap()]);
    assert_eq!(
        readable_scopes(&scopes, &grant),
        vec![SnapshotScopeId::new("quote.bid").unwrap()]
    );
}
