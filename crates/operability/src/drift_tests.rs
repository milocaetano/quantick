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

/// What `drift` compares the fixture rows against, so each case below is one
/// change to an otherwise clean interface.
struct Interface {
    registered: Vec<Registered>,
    excused: Vec<(Source, &'static str, &'static str)>,
    capabilities: BTreeSet<String>,
}

/// Two rows, one per mapping, and an interface that agrees with them: it
/// registers exactly what they claim, excuses one menu entry no row claims,
/// and offers the capability the first row names.
fn clean_fixture() -> ([UiBehaviour; 2], Interface) {
    let rows = [
        UiBehaviour {
            id: "fixture.mark",
            title: "Mark the chart",
            reach: "a hotkey",
            keys: &[(Source::Hotkey, "MARK_SHORTCUT")],
            mapping: Mapping::Capabilities(&["fixture.mark.create"]),
        },
        UiBehaviour {
            id: "fixture.brush",
            title: "Paint with the brush",
            reach: "the tool rail",
            keys: &[(Source::DrawingTool, "brush")],
            mapping: Mapping::Excluded {
                class: ExclusionClass::PendingCapability,
                reason: "a fixture, long enough for the legibility check to accept it",
            },
        },
    ];
    let interface = Interface {
        registered: vec![
            Registered::new(Source::Hotkey, "MARK_SHORTCUT"),
            Registered::new(Source::DrawingTool, "brush"),
            Registered::new(Source::MenuEntry, "Fixture Menu"),
        ],
        excused: vec![(
            Source::MenuEntry,
            "Fixture Menu",
            "a fixture: a menu entry that is not a behaviour",
        )],
        capabilities: BTreeSet::from(["fixture.mark.create".to_owned()]),
    };
    (rows, interface)
}

/// Each way the matrix and the interface disagree is named, as the only
/// finding, by a message that points at the entry or the list to fix.
///
/// The guard is proven to fail rather than believed to: every case starts
/// from an interface `drift` accepts and changes one thing.
#[test]
fn each_disagreement_is_the_one_finding_drift_names() {
    let (rows, clean) = clean_fixture();
    assert_eq!(
        drift(
            &rows,
            &clean.registered,
            &clean.excused,
            &clean.capabilities
        ),
        vec![],
        "the clean fixture has to pass, or the cases below prove nothing"
    );

    type Change = fn(&mut Interface);
    let cases: [(&str, Change, Drift, &str); 5] = [
        (
            "a registered behaviour with no row",
            |interface| {
                interface
                    .registered
                    .push(Registered::new(Source::DrawingTool, "fixture-tool"));
            },
            Drift::Unclaimed {
                source: Source::DrawingTool,
                key: "fixture-tool".to_owned(),
            },
            "fixture-tool",
        ),
        (
            "a row naming an unregistered capability",
            |interface| {
                interface.capabilities.remove("fixture.mark.create");
            },
            Drift::UnknownCapability {
                behaviour: "fixture.mark",
                capability: "fixture.mark.create".to_owned(),
            },
            "fixture.mark.create",
        ),
        (
            "a row claiming a departed entry",
            |interface| {
                interface.registered.retain(|entry| entry.key != "brush");
            },
            Drift::Orphan {
                behaviour: "fixture.brush",
                source: Source::DrawingTool,
                key: "brush".to_owned(),
            },
            "brush",
        ),
        (
            "an entry both claimed and excused",
            |interface| {
                interface.excused.push((
                    Source::Hotkey,
                    "MARK_SHORTCUT",
                    "a fixture contradiction: a row already claims this hotkey",
                ));
            },
            Drift::ClaimedAndExcused {
                source: Source::Hotkey,
                key: "MARK_SHORTCUT".to_owned(),
                behaviour: "fixture.mark",
            },
            "NOT_A_BEHAVIOUR",
        ),
        (
            "an excuse for a departed entry",
            |interface| {
                interface.excused.push((
                    Source::MenuEntry,
                    "A Menu Nothing Draws",
                    "a fixture: an excuse left behind by a menu entry that is gone",
                ));
            },
            Drift::StaleExcuse {
                source: Source::MenuEntry,
                key: "A Menu Nothing Draws".to_owned(),
            },
            "NOT_A_BEHAVIOUR",
        ),
    ];

    for (case, change, expected, named) in cases {
        let (rows, mut interface) = clean_fixture();
        change(&mut interface);
        let findings = drift(
            &rows,
            &interface.registered,
            &interface.excused,
            &interface.capabilities,
        );
        assert_eq!(findings, vec![expected], "{case}: the only finding");
        assert!(
            findings[0].message().contains(named),
            "{case}: the message names `{named}`: {}",
            findings[0].message()
        );
    }
}
