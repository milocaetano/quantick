//! The gate the transport tests' seam ships under. Everything else the
//! gateway does needs a window with every standard family, which only the UI
//! crate has, so its tests drive the gateway there, through the seams.

/// D17: the seam that starts a gateway under a named ceiling — how the
/// trade-shaping dedup test reaches the `trader` ceiling no grant hands
/// out — ships only under `test-support`, which the graph guard admits from
/// a `[dev-dependencies]` table alone, so a release binary cannot hand that
/// ceiling out by calling it; `quantick_control_host::grant`'s tests prove
/// no grant can either. The seat's own entry under a named ceiling has the
/// same proof beside it in `quantick-gateway`.
#[test]
fn the_named_ceiling_seam_is_compiled_for_tests_alone() {
    let source = include_str!("../gateway.rs");
    let declarations: Vec<usize> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.trim() == "pub mod retry_seams;")
        .map(|(index, _)| index)
        .collect();
    assert_eq!(declarations.len(), 1, "one declaration of the seam module");
    // The attributes stacked on the declaration: the seam file's `#[path]`
    // sits between, so the gate is any of them, not only the nearest.
    let lines: Vec<&str> = source.lines().collect();
    let mut attributes = lines[..declarations[0]]
        .iter()
        .rev()
        .take_while(|line| line.trim().starts_with("#["));
    assert!(
        attributes.any(|line| line.trim() == "#[cfg(feature = \"test-support\")]"),
        "the seam module ships only in a test-support build"
    );
}

/// Access over no window: the modules the contract's own reads name, no scope.
fn bare_access() -> super::ControlAccess<()> {
    let mut projections =
        super::ProjectionRegistry::new(std::sync::Arc::new(super::super::SystemClock));
    for name in ["chart", "interaction", "health", "scene"] {
        let descriptor = quantick_control::registry::ModuleDescriptor {
            id: quantick_control::id::ModuleId::new(name).unwrap(),
            title: name.to_owned(),
            description: name.to_owned(),
        };
        projections
            .register_module(descriptor, |_: &()| 0_u64)
            .unwrap();
    }
    super::ControlAccess::with_registries(
        projections,
        super::ActionRegistry::new(),
        super::BuildIdentity {
            application_version: "fixture",
            git_commit: None,
        },
    )
    .expect("empty registries are valid")
}

/// `QUANTICK_CONTROL_ACCESS`: `screenshot` ticks exactly the evidence and
/// screenshot grants the panel shows, and the panel can untick them again.
#[test]
fn the_launch_grant_ticks_evidence_and_screenshot_only_when_asked() {
    use quantick_stores::launch_env::ControlAccessLaunch;
    const TICKED: [&str; 2] = ["observe.evidence", "observe.screenshot"];
    for (launch, opens, ticked) in [
        (ControlAccessLaunch::Off, false, false),
        (ControlAccessLaunch::Observer, true, false),
        (ControlAccessLaunch::Screenshot, true, true),
    ] {
        let mut access = bare_access();
        let before = access.seat().scopes().clone();
        assert_eq!(access.launch_grant(launch), opens, "{launch:?} opens");
        let added: Vec<&str> = (access.seat().scopes().difference(&before))
            .map(|id| id.as_str())
            .collect();
        let expected: &[&str] = if ticked { &TICKED } else { &[] };
        assert_eq!(added, expected, "{launch:?} ticks");
        assert_eq!(access.panel_facts().analyst, ticked, "{launch:?} panel");
        for id in TICKED {
            access.request_permission(quantick_control::id::PermissionId::new(id).unwrap(), false);
        }
        assert_eq!(access.seat().scopes(), &before, "{launch:?} unticks");
    }
}
