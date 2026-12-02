//! The drift comparison over fixture rows, moved here from the app, whose
//! own tests run it against the interface's registries.

use super::*;

/// A row that claims nothing and declares nothing is drift, not a gesture.
///
/// The two used to be the same thing: a row with no keys was counted among
/// the behaviours no registry stands behind, and the generated document
/// said so to its reader. A forgotten key looks exactly like that from the
/// outside, so the document was making a claim about the interface on the
/// evidence of an empty list.
#[test]
fn a_row_that_claims_and_declares_nothing_is_drift() {
    let capabilities = registered_capability_ids().expect("the inventory parses");
    let rows = [UiBehaviour {
        id: "fixture.forgotten",
        title: "A row whose author forgot the key",
        reach: "somewhere",
        keys: &[],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "a fixture, long enough for the legibility check to accept it",
        },
    }];

    let findings = drift(&rows, &[], &[], &capabilities);
    assert_eq!(
        findings,
        vec![Drift::Unclassified {
            behaviour: "fixture.forgotten",
        }]
    );
}

/// And a declaration is accepted rather than treated as a claim on some
/// registry: an `authored` key is a reason, so no walk can orphan it.
#[test]
fn an_authored_declaration_is_not_a_claim() {
    let capabilities = registered_capability_ids().expect("the inventory parses");
    let rows = [UiBehaviour {
        id: "fixture.gesture",
        title: "A drag nothing registers",
        reach: "the canvas",
        keys: &[(
            Source::Authored,
            "a pointer drag the canvas handles directly",
        )],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "a fixture, long enough for the legibility check to accept it",
        },
    }];

    assert!(drift(&rows, &[], &[], &capabilities).is_empty());
}
