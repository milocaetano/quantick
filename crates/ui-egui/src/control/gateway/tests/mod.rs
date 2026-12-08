// The `gateway.rs` unit tests, kept as two child modules of `crate::control::gateway`.
//
// They stay inside the crate rather than moving to `crates/ui-egui/tests/`: an
// integration test is a separate crate and sees only `quantick-ui-egui`'s public
// API, while these reach `ControlAccess`'s private items and the private
// `GatewayOptions`. A child module sees its ancestor's private items, so the
// split costs no widened visibility in production code.
//
// The one `use super::*` below binds `gateway.rs`'s scope here, and each nested
// module's own `use super::*` reaches it in one further hop: a child sees an
// ancestor's private bindings, glob-imported ones included. So the scope inside
// both modules is the scope they had while they lived in `gateway.rs`.
//
// Both carry a `_tests` suffix. Siblings glob each other in through the same
// `use super::*`, and a module named `tests` would be a name every future
// sibling has to step around; the suffix is the convention `app/tests/` settled
// on for the same reason.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

mod gateway_tests {
    use super::*;

    /// A directory that does not exist yet — the only caller asserts exactly
    /// that — inside this thread's own scratch folder, which is removed when
    /// the thread ends whether or not anything ever created it.
    fn unique_test_directory(name: &str) -> PathBuf {
        static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(1);
        crate::scratch::thread_dir("control-gateway").join(format!(
            "{name}-{}",
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn empty_discovery_returns_a_next_step_without_creating_or_starting_anything() {
        let directory = unique_test_directory("empty-discovery");
        assert!(!directory.exists());

        let discovery = quantick_control_local::client::discover_in(
            &directory,
            &quantick_control_local::client::ConnectOptions::observer(
                "gateway unit test",
                "0.0.0",
                BTreeSet::new(),
            ),
        )
        .unwrap();
        assert!(discovery.clients.is_empty());
        assert!(discovery.issues.is_empty());
        assert!(!discovery.next_steps.is_empty());
        assert!(!directory.exists());

        let error = discovery.select(None).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INSTANCE_GONE);
        assert!(!error.context.next_steps.is_empty());
        assert!(!directory.exists());
    }

    /// Every seat transition lands in `settle_door`; which ones close the door
    /// is `quantick-gateway`'s seat tests. A closed door bumps the evidence
    /// epoch, drops the held capture and forgets the semantic baseline.
    #[test]
    fn a_closed_door_drops_what_came_through_it() {
        let mut access = ControlAccess::new();
        let epoch = access.evidence.epoch();
        access.captures.local_window = Some(WireU64::new(0));
        access.settle_door(Door::Open);
        assert_eq!(
            access.evidence.epoch(),
            epoch,
            "an open door keeps the evidence"
        );
        assert!(access.captures.local_window.is_some());
        access.settle_door(Door::Closed);
        assert!(
            access.evidence.epoch() > epoch,
            "retained bundles are forgotten"
        );
        assert!(access.captures.local_window.is_none());
        assert!(access.semantic_baseline.is_none());
    }
}

mod cockpit_tier_tests {
    /// D17: the seam that starts a gateway under a named ceiling — how the
    /// trade-shaping dedup test reaches the `trader` ceiling no grant hands
    /// out — exists in the test build only. Its module is declared under
    /// `#[cfg(test)]`, and nowhere else, so a release binary cannot hand that
    /// ceiling out by calling it; `quantick_control_host::grant`'s tests prove
    /// no grant can either. The seat's own entry under a named ceiling has the
    /// same proof beside it in `quantick-gateway`.
    #[test]
    fn the_named_ceiling_seam_is_compiled_for_tests_alone() {
        let source = include_str!("../../gateway.rs");
        let declarations: Vec<usize> = source
            .lines()
            .enumerate()
            .filter(|(_, line)| line.trim() == "mod retry_seams;")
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
            attributes.any(|line| line.trim() == "#[cfg(test)]"),
            "the seam module ships only in the test build"
        );
        assert!(
            !source.contains("fn enable_for_test_under_ceiling"),
            "the named-ceiling entry point lives in the test-only seam, not in gateway.rs"
        );
    }
}
