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
