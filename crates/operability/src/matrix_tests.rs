use std::collections::BTreeSet;

use super::super::{Drift, ExclusionClass, Registered, drift};
use super::*;

/// A hygiene check the drift function performs and nothing else would:
/// two rows may not claim the same registry entry, and a row may not claim
/// an `authored` key.
#[test]
fn the_guard_catches_a_contested_claim() {
    let capabilities: BTreeSet<String> = BTreeSet::new();
    let rows = [
        super::super::UiBehaviour {
            id: "fixture.one",
            title: "One",
            reach: "nowhere",
            keys: &[(Source::Hotkey, "FIXTURE_SHORTCUT")],
            mapping: Mapping::Excluded {
                class: ExclusionClass::PendingCapability,
                reason: "a fixture, long enough for the legibility check to accept it",
            },
        },
        super::super::UiBehaviour {
            id: "fixture.two",
            title: "Two",
            reach: "nowhere",
            keys: &[(Source::Hotkey, "FIXTURE_SHORTCUT")],
            mapping: Mapping::Excluded {
                class: ExclusionClass::PendingCapability,
                reason: "a fixture, long enough for the legibility check to accept it",
            },
        },
    ];
    let registered = [Registered::new(Source::Hotkey, "FIXTURE_SHORTCUT")];
    let findings = drift(&rows, &registered, &[], &capabilities);
    assert_eq!(
        findings,
        vec![Drift::DuplicateClaim {
            source: Source::Hotkey,
            key: "FIXTURE_SHORTCUT".to_owned(),
            behaviours: ["fixture.one", "fixture.two"],
        }]
    );
}
