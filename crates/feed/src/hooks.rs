//! Launch hooks on the feed's side: the captured values, the registry's
//! rendering and the check for a `QUANTICK_*` nothing declares.
//! `quantick-ui-egui`'s `hooks` module owns the `OWNERS` table — read it first.
//! The declaration type and macro, with `CapturedInputs`, `catalog` and
//! `names`, live in `quantick-operability`, below both this crate and the
//! headless launch scenario. They are re-exported here for `quantick-ui-egui`
//! alone: its dependency ceiling (`APP_DEPENDENCY_CEILING` in
//! `crates/guards/src/graph.rs`) has no room for a direct edge.

#[cfg(any(test, feature = "harness"))]
pub mod captured;
pub mod registry;
#[cfg(any(test, feature = "harness"))]
mod staged_broker;

#[cfg(any(test, feature = "harness"))]
pub use staged_broker::staged_broker;

pub use quantick_operability::declare_hooks;
pub use quantick_operability::hooks::{CapturedInputs, HookSpec, catalog, names};

/// The `QUANTICK_*` names in `environment` that nothing declares and no
/// `exempt` row excuses, sorted and unique. The environment is an iterator
/// rather than a read, so a test exercises the real comparison without
/// touching process state (setting a variable is `unsafe` in this edition
/// and racy under a threaded test runner).
pub fn undeclared<'a>(
    environment: impl Iterator<Item = &'a str>,
    declared: &std::collections::BTreeSet<&'static str>,
    exempt: &[(&str, &str)],
) -> Vec<String> {
    let mut out: Vec<String> = environment
        .filter(|name| name.starts_with("QUANTICK_"))
        .filter(|name| !declared.contains(name))
        .filter(|name| !exempt.iter().any(|(known, _)| known == name))
        .map(str::to_owned)
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
#[path = "hooks_tests.rs"]
mod hooks_tests;
