//! The system scope docked on a host that names its build.
use super::*;
use crate::clock::HostClock;
use std::{sync::Arc, time::Duration};

struct Host;

struct Build;

impl BuiltBy for Build {
    const BUILD: BuildIdentity = BuildIdentity {
        application_version: "9.8.7",
        git_commit: Some("abc123"),
    };
}

struct FixedClock;

impl HostClock for FixedClock {
    fn unix_ms(&self) -> i64 {
        1_000
    }
    fn monotonic(&self) -> Duration {
        Duration::ZERO
    }
}

#[test]
fn the_scope_reports_the_build_the_host_names() {
    let mut registry = ProjectionRegistry::<Host>::new(Arc::new(FixedClock));
    register::<_, Build>(&mut registry).expect("the system module docks once");
    let scopes: Vec<_> = registry
        .descriptors()
        .map(|scope| {
            (
                scope.scope_id.as_str().to_owned(),
                scope.module_id.as_str().to_owned(),
            )
        })
        .collect();
    assert_eq!(scopes, [(SCOPE_ID.to_owned(), MODULE_ID.to_owned())]);
    let snapshot = project::<_, Build>(
        &Host,
        CaptureContext {
            captured_at_unix_ms: 1_000,
        },
    );
    assert_eq!(
        (
            snapshot.application_version.as_str(),
            snapshot.git_commit.as_deref()
        ),
        ("9.8.7", Some("abc123"))
    );
    assert_eq!(snapshot.git_commit_provenance, "build_environment");
}

#[test]
fn a_second_dock_is_refused() {
    let mut registry = ProjectionRegistry::<Host>::new(Arc::new(FixedClock));
    register::<_, Build>(&mut registry).expect("the first dock succeeds");
    assert!(register::<_, Build>(&mut registry).is_err());
}
