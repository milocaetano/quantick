use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use super::*;

const NOW_MS: i64 = 1_700_000_000_000;

/// A clock the test tells: a fixed wall time, and a monotonic reading
/// that advances by `step_us` every time it is read.
struct FixedClock {
    step_us: u64,
    reads: AtomicU64,
}

impl HostClock for FixedClock {
    fn unix_ms(&self) -> i64 {
        NOW_MS
    }

    fn monotonic(&self) -> Duration {
        let reads = self.reads.fetch_add(1, Ordering::SeqCst);
        Duration::from_micros(reads * self.step_us)
    }
}

struct Host {
    price: u32,
}

#[derive(Serialize, JsonSchema)]
struct PriceDto {
    price: u32,
}

fn registry(step_us: u64) -> ProjectionRegistry<Host> {
    let mut registry = ProjectionRegistry::new(Arc::new(FixedClock {
        step_us,
        reads: AtomicU64::new(0),
    }));
    registry
        .register_module(
            ModuleDescriptor {
                id: ModuleId::new("quote").unwrap(),
                title: "Quote".to_owned(),
                description: "The one number this host shows.".to_owned(),
            },
            |host: &Host| host.price,
        )
        .unwrap();
    registry
        .register_scope(
            SnapshotScopeId::new("quote.price").unwrap(),
            ModuleId::new("quote").unwrap(),
            1,
            "Price",
            "The price the host holds.",
            &["observe"],
            |host: &Host, _| PriceDto { price: host.price },
        )
        .unwrap();
    registry
}

fn scope() -> Vec<SnapshotScopeId> {
    vec![SnapshotScopeId::new("quote.price").unwrap()]
}

fn instance() -> InstanceId {
    InstanceId::from_bytes([0x42; 16])
}

#[test]
fn a_capture_is_stamped_and_timed_by_the_injected_clock() {
    let mut registry = registry(250);
    let capture = registry
        .capture(&Host { price: 7 }, &instance(), &scope())
        .unwrap()
        .into_serialized()
        .unwrap();

    assert_eq!(capture.captured_at_unix_ms, NOW_MS);
    assert_eq!(capture.capture_elapsed_us, WireU64::new(250));
    assert!(capture.capture_within_budget);
    assert_eq!(registry.performance().last_capture_us, 250);
    assert_eq!(registry.performance().budget_violations, 0);
}

#[test]
fn a_capture_over_budget_is_counted_by_the_injected_clock() {
    let mut registry = registry(CONTROL_UI_BUDGET_US + 1);
    let capture = registry
        .capture(&Host { price: 7 }, &instance(), &scope())
        .unwrap()
        .into_serialized()
        .unwrap();

    assert!(!capture.capture_within_budget);
    assert_eq!(registry.performance().budget_violations, 1);
}

#[test]
fn registration_refuses_what_the_contract_could_not_publish() {
    let mut registry = registry(1);
    let register = |registry: &mut ProjectionRegistry<Host>,
                    scope: &str,
                    module: &str,
                    version,
                    permissions: &[&str]| {
        registry.register_scope(
            SnapshotScopeId::new(scope).unwrap(),
            ModuleId::new(module).unwrap(),
            version,
            "Price",
            "The price the host holds.",
            permissions,
            |host: &Host, _| PriceDto { price: host.price },
        )
    };

    assert_eq!(
        register(&mut registry, "quote.price", "quote", 1, &["observe"]),
        Err(ProjectionRegistryError::DuplicateScope(
            SnapshotScopeId::new("quote.price").unwrap()
        ))
    );
    assert_eq!(
        register(&mut registry, "depth.price", "depth", 1, &["observe"]),
        Err(ProjectionRegistryError::UnknownModule(
            ModuleId::new("depth").unwrap()
        ))
    );
    for (scope, version, permissions) in [
        ("quote.zero", 0, &["observe"][..]),
        ("depth.price", 1, &["observe"][..]),
        ("quote.none", 1, &[][..]),
    ] {
        assert!(matches!(
            register(&mut registry, scope, "quote", version, permissions),
            Err(ProjectionRegistryError::InvalidDescriptor(_))
        ));
    }
}

#[test]
fn a_module_revision_moves_only_when_the_host_state_does() {
    let mut registry = registry(1);
    let revision = |registry: &mut ProjectionRegistry<Host>, price| {
        registry
            .capture(&Host { price }, &instance(), &scope())
            .unwrap()
            .into_serialized()
            .unwrap()
            .module_revisions[0]
            .revision
    };

    assert_eq!(revision(&mut registry, 7), WireU64::new(1));
    assert_eq!(revision(&mut registry, 7), WireU64::new(1));
    assert_eq!(revision(&mut registry, 8), WireU64::new(2));
}

/// Every capture takes the next revision, one apart, and names each
/// registered scope it was not asked for.
#[test]
fn each_capture_counts_up_by_one_and_names_the_scopes_it_left_out() {
    let mut registry = registry(1);
    registry
        .register_scope(
            SnapshotScopeId::new("quote.spread").unwrap(),
            ModuleId::new("quote").unwrap(),
            1,
            "Spread",
            "The spread the host holds.",
            &["observe"],
            |host: &Host, _| PriceDto { price: host.price },
        )
        .unwrap();
    let mut capture = |price| {
        registry
            .capture(&Host { price }, &instance(), &scope())
            .unwrap()
            .into_serialized()
            .unwrap()
    };
    let first = capture(7);
    assert_eq!(
        first.omitted_scopes,
        [SnapshotScopeId::new("quote.spread").unwrap()]
    );
    assert_eq!(first.capture_revision, WireU64::new(1));
    assert_eq!(capture(7).capture_revision, WireU64::new(2), "unchanged");
    assert_eq!(capture(8).capture_revision, WireU64::new(3), "changed");
}
