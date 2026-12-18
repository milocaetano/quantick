use quantick_control_handlers::ui_behaviour_matrix::UI_BEHAVIOURS;
use quantick_operability::registry::NOT_A_BEHAVIOUR;
use quantick_operability::{Source, drift};

use super::sources;

/// The authoritative check on the table: every behaviour the interface
/// registers has a row, every row claims something that exists, and every
/// capability a row names is registered.
///
/// This is the test an agent adding a hotkey or a drawing tool will see
/// fail, so it prints every finding rather than the first.
#[test]
fn the_matrix_covers_every_registered_behaviour() {
    let capabilities = quantick_shell_runtime::control_hosting::docs::standard_contract::<
        crate::app::ControlWindow,
        crate::control::registry::Lens,
    >()
    .expect("the control registry builds")
    .registry()
    .capabilities()
    .map(|descriptor| descriptor.id.as_str().to_owned())
    .collect();
    let findings = drift(
        UI_BEHAVIOURS,
        &sources::registered(),
        NOT_A_BEHAVIOUR,
        &capabilities,
    );
    assert!(
        findings.is_empty(),
        "the UI behaviour matrix and the interface disagree:\n{}",
        findings
            .iter()
            .map(|finding| format!("  - {}", finding.message()))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// Every source the enum calls walked is actually walked.
///
/// `Source` is closed on purpose — a registry the enum does not know about
/// is one nothing walks — but closing it puts the variant, its name and
/// its walk in three places, and the failure that costs is silent: a
/// variant added and never added to `registered`, listed in the
/// document's appendix as a source the guard walks while nothing checks it.
/// This is the assertion that makes that failure loud.
#[test]
fn every_walked_source_yields_at_least_one_registration() {
    let registered = sources::registered();
    for source in Source::ALL {
        if !source.is_walked() {
            continue;
        }
        assert!(
            registered.iter().any(|entry| entry.source == source),
            "`Source::{}` says it is walked and `sources::registered` yields nothing for it",
            source.as_str()
        );
    }
}
