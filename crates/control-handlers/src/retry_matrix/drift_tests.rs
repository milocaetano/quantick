//! The schema walk the drift check reads a readback's paths through, the
//! placeholder fill it checks a replay sample through, and [`drift`]'s own
//! fixtures: each hands it a table with one thing wrong and checks the finding
//! names it — because a drift check that has never been seen to fail is a
//! drift check nobody knows works.
//!
//! The fixtures run against a contract written here: one module, two scopes,
//! and a mutable action per idempotency policy, one of them with an input
//! schema. The app's own guard holds the real registry to the real rows.

use std::sync::Arc;

use quantick_control::envelope::ActorContext;
use quantick_control::error::ControlError;
use quantick_control::id::SnapshotScopeId;
use quantick_control::limits::CONTROL_IDEMPOTENCY_RECORD_MAX_BYTES;
use quantick_control::registry::ModuleDescriptor;
use quantick_control::system::BuildIdentity;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{self, DURABLE, Posture, Spec, module, spec_descriptor};
use quantick_control_host::clock::HostClock;
use quantick_control_host::evidence::EvidenceStore;
use quantick_control_host::projection::{CaptureContext, ProjectionRegistry};
use serde_json::json;

use super::*;
use crate::observer::ObserverContract;
use quantick_control_wire::readback::{Expect, journal, snapshot};

/// Optional, under the cockpit, read back by snapshot and replayed from state.
const RENAME: &str = "fixture.tab.rename";
/// Forbidden, under the annotate tier, read back through the journal.
const TOAST: &str = "fixture.toast";
/// Required, under the desk grant, in a module whose calls owe a row.
const SAVE: &str = "trade.fixture.save";
/// Optional, with an input schema its replay sample must satisfy.
const SETTINGS: &str = "fixture.settings.open";
/// A scope the default grant reads.
const LAYOUT_SCOPE: &str = "fixture.layout";
/// A scope behind `observe.paper`, which no default grant holds.
const PAPER_SCOPE: &str = "fixture.paper";

/// What both scopes publish: a plain field and an array of objects.
#[derive(serde::Serialize, schemars::JsonSchema)]
struct Layout {
    active_tab_id: u64,
    tabs: Vec<Tab>,
}

#[derive(serde::Serialize, schemars::JsonSchema)]
struct Tab {
    title: String,
}

struct Clock;
impl HostClock for Clock {
    fn unix_ms(&self) -> i64 {
        0
    }
    fn monotonic(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

fn acts(_: &mut (), _: &mut (), _: &ActorContext, _: &Value) -> Result<Value, ControlError> {
    Ok(json!({}))
}

fn action(
    id: &'static str,
    permissions: &'static [&'static str],
    posture: Posture,
) -> quantick_control::registry::CapabilityDescriptor {
    let mut descriptor = spec_descriptor::<(), ()>(&Spec {
        id,
        module: "fixture",
        title: id,
        description: id,
        permissions,
        stale_input_safety: Some("Read the row's readback before retrying."),
        posture,
        pagination: None,
    });
    descriptor.input_schema = json!({ "type": "object", "additionalProperties": false });
    descriptor
}

fn contract() -> ObserverContract<(), ()> {
    let mut projections = ProjectionRegistry::new(Arc::new(Clock));
    // The observer's own reads name the first three; the fixture's are ours.
    for name in ["chart", "health", "scene", "fixture"] {
        projections
            .register_module(
                ModuleDescriptor {
                    id: module(name),
                    title: name.to_owned(),
                    description: name.to_owned(),
                },
                |_: &()| 0_u64,
            )
            .expect("the module registers");
    }
    for (scope, permission) in [
        (LAYOUT_SCOPE, "observe.workspace"),
        (PAPER_SCOPE, "observe.paper"),
    ] {
        projections
            .register_scope(
                SnapshotScopeId::new(scope).expect("a valid scope id"),
                module("fixture"),
                1,
                scope,
                scope,
                &[permission],
                |_: &(), _: CaptureContext| Layout {
                    active_tab_id: 0,
                    tabs: Vec::new(),
                },
            )
            .expect("the scope registers");
    }
    let mut actions = ActionRegistry::new();
    let forbidden = Posture {
        effect: authority::ANNOTATE_EFFECT_ID,
        idempotency: IdempotencyPolicy::Forbidden,
        ..DURABLE
    };
    let required = Posture {
        idempotency: IdempotencyPolicy::Required,
        cost: CONTROL_IDEMPOTENCY_RECORD_MAX_BYTES,
        ..DURABLE
    };
    let mut settings = action(
        SETTINGS,
        authority::COCKPIT_PERMISSIONS,
        authority::TRANSIENT,
    );
    settings.input_schema = json!({
        "type": "object",
        "properties": { "slot_id": { "type": "string" } },
        "required": ["slot_id"],
        "additionalProperties": false
    });
    let mut save = action(SAVE, authority::DESK_PERMISSIONS, required);
    save.module = module(authority::TRADE_MODULE_ID);
    for descriptor in [
        action(RENAME, authority::LAYOUT_PERMISSIONS, DURABLE),
        action(TOAST, &[authority::ANNOTATE_PERMISSION_ID], forbidden),
        save,
        settings,
    ] {
        actions
            .register(
                descriptor,
                acts,
                quantick_control_host::actions::ReplayTrace::Recorded,
            )
            .expect("the action docks");
    }
    ObserverContract::new(
        &projections,
        Arc::new(actions),
        EvidenceStore::new(),
        BuildIdentity {
            application_version: "fixture",
            git_commit: None,
        },
    )
    .expect("the contract builds")
}

/// One row per synthetic action, each agreeing with the contract.
fn rows() -> Vec<Readback> {
    let proof: &'static [&'static str] = &["fixture_proof"];
    vec![
        snapshot(
            RENAME,
            IdempotencyPolicy::Optional,
            LAYOUT_SCOPE,
            "tabs[].title",
            "the new title",
            proof,
        )
        .replays_stateful(),
        journal(
            TOAST,
            IdempotencyPolicy::Forbidden,
            "fixture.toasted",
            "text",
            "one more event",
            proof,
        ),
        snapshot(
            SAVE,
            IdempotencyPolicy::Required,
            LAYOUT_SCOPE,
            "active_tab_id",
            "the saved tab",
            proof,
        ),
        snapshot(
            SETTINGS,
            IdempotencyPolicy::Optional,
            LAYOUT_SCOPE,
            "active_tab_id",
            "unchanged",
            proof,
        )
        .replays(1, Expect::Stays, r#"{"slot_id": "a"}"#),
    ]
}

/// [`rows`] with `edit` applied to the row for `capability`.
fn with_row(capability: &str, edit: impl Fn(&mut Readback)) -> Vec<Readback> {
    let mut rows = rows();
    let row = rows
        .iter_mut()
        .find(|row| row.capability == capability)
        .expect("the row exists");
    edit(row);
    rows
}

fn assert_finds(rows: &[Readback], expected: &Drift) {
    let findings = drift(rows, contract().capabilities());
    assert!(
        findings.contains(expected),
        "expected {expected:?} among {findings:?}"
    );
}

/// The premise every fixture below stands on: the unedited rows agree with
/// the contract, so each finding is the one edit's.
#[test]
fn the_fixture_rows_agree_with_their_contract() {
    let findings = drift(&rows(), contract().capabilities());
    assert!(findings.is_empty(), "{findings:?}");
}

/// The case the guard exists for: a call that can cost money, protection or
/// access, registered tomorrow with no word on how a client reconciles it. A
/// call that cannot owes no row.
#[test]
fn only_a_guarded_capability_without_a_row_is_drift() {
    let without = |capability: &str| -> Vec<Drift> {
        let mut rows = rows();
        rows.retain(|row| row.capability != capability);
        drift(&rows, contract().capabilities())
    };
    assert_eq!(
        without(SAVE),
        [Drift::Unmapped {
            capability: SAVE.to_owned(),
        }]
    );
    assert_eq!(without(RENAME), []);
}

/// What owes a row, read from the registered module and permissions.
#[test]
fn money_protection_and_access_calls_need_a_row() {
    type Case = (&'static str, &'static str, &'static [&'static str], bool);
    let cases: [Case; 9] = [
        ("trade permission", "fixture", &["trade"], true),
        (
            "closes positions",
            "fixture",
            &["cockpit", "cockpit.recover"],
            true,
        ),
        (
            "attaches a script",
            "indicator",
            &["annotate", "annotate.script"],
            true,
        ),
        (
            "unheard-of permission",
            "fixture",
            &["cockpit", "access.grant"],
            true,
        ),
        ("trading module", "trade", &["annotate"], true),
        ("strategy module", "strategy", &["annotate"], true),
        ("session module", "session", &["cockpit"], true),
        (
            "arranges the screen",
            "layout",
            &["cockpit", "cockpit.layout"],
            false,
        ),
        ("draws", "annotate", &["annotate"], false),
    ];
    for (name, owner, permissions, expected) in cases {
        let mut descriptor = action("fixture.case", permissions, DURABLE);
        descriptor.module = module(owner);
        assert_eq!(needs_row(&descriptor), expected, "{name}");
        descriptor.read_only = true;
        assert!(!needs_row(&descriptor), "{name}, read only");
    }
}

/// A row for something that is gone, or for a read that needs no
/// reconciling, is a row describing a registry that does not exist.
#[test]
fn a_row_for_no_mutable_capability_is_drift() {
    let mut rows = rows();
    let template = rows[0];
    for capability in ["fixture.tab.delete", SNAPSHOT_CAPABILITY_ID] {
        rows.push(Readback {
            capability,
            ..template
        });
    }
    for capability in ["fixture.tab.delete", SNAPSHOT_CAPABILITY_ID] {
        assert_finds(
            &rows,
            &Drift::Orphan {
                capability: capability.to_owned(),
            },
        );
    }
}

#[test]
fn a_second_row_for_one_capability_is_drift() {
    let mut rows = rows();
    rows.push(rows[1]);
    assert_finds(
        &rows,
        &Drift::Duplicate {
            capability: TOAST.to_owned(),
        },
    );
}

/// The policy each row expects is the policy its descriptor publishes, and a
/// move on either side fails.
#[test]
fn a_policy_the_descriptor_no_longer_publishes_is_drift() {
    let rows = with_row(RENAME, |row| row.policy = IdempotencyPolicy::Forbidden);
    assert_finds(
        &rows,
        &Drift::PolicyMoved {
            capability: RENAME.to_owned(),
            expected: IdempotencyPolicy::Forbidden,
            published: IdempotencyPolicy::Optional,
        },
    );
}

/// A readback the inventory lacks is no readback, and a "readback" that can
/// itself act would change the state it claims to report.
#[test]
fn a_readback_the_registry_lacks_or_that_acts_is_drift() {
    let unknown = with_row(SAVE, |row| row.read = "fixture.peek");
    assert_finds(
        &unknown,
        &Drift::UnknownRead {
            capability: SAVE.to_owned(),
            read: "fixture.peek".to_owned(),
        },
    );
    let acting = with_row(SAVE, |row| row.read = TOAST);
    assert_finds(
        &acting,
        &Drift::ReadNotReadOnly {
            capability: SAVE.to_owned(),
            read: TOAST.to_owned(),
        },
    );
}

/// A read with the wrong kind of selector is a row no client can follow: a
/// journal read with no event kind, a snapshot read handed an event kind, and
/// a read that has no readback grammar at all.
#[test]
fn a_read_with_a_selector_it_does_not_take_is_drift() {
    let expected = |read: &str| Drift::ReadShape {
        capability: TOAST.to_owned(),
        read: read.to_owned(),
    };
    let no_kind = with_row(TOAST, |row| row.event = None);
    assert_finds(&no_kind, &expected(EVENTS_READ_CAPABILITY_ID));
    let snapshot_with_kind = with_row(TOAST, |row| {
        row.read = SNAPSHOT_CAPABILITY_ID;
        row.scope = Some(LAYOUT_SCOPE);
    });
    assert_finds(&snapshot_with_kind, &expected(SNAPSHOT_CAPABILITY_ID));
    let other_read = with_row(TOAST, |row| row.read = authority::DESCRIBE_CAPABILITY_ID);
    assert_finds(&other_read, &expected(authority::DESCRIBE_CAPABILITY_ID));
}

#[test]
fn a_scope_the_registry_lacks_is_drift() {
    let rows = with_row(RENAME, |row| row.scope = Some("fixture.layouts"));
    assert_finds(
        &rows,
        &Drift::UnknownScope {
            capability: RENAME.to_owned(),
            scope: "fixture.layouts".to_owned(),
        },
    );
}

/// A field the scope's published schema does not carry is a field no client
/// can read — renamed, or never there — and the walk has to see through an
/// array without its `[]` as well as through a name that is simply wrong, on
/// every path a field names.
#[test]
fn a_field_the_scope_schema_lacks_is_drift() {
    for field in ["tabs.title", "tabs[].name", "active_tab_id, tabs.title"] {
        let rows = with_row(RENAME, |row| row.field = field);
        assert_finds(
            &rows,
            &Drift::FieldMissing {
                capability: RENAME.to_owned(),
                scope: LAYOUT_SCOPE.to_owned(),
                field: field.to_owned(),
            },
        );
    }
}

/// A caller granted the call must be able to read it back without asking the
/// trader for more: the paper scope sits behind `observe.paper`, which the
/// annotate tier's grant does not hold, so an annotate row reading it back
/// there reconciles nothing for its caller.
#[test]
fn a_readback_beyond_the_callers_grant_is_drift() {
    let rows = with_row(TOAST, |row| {
        row.read = SNAPSHOT_CAPABILITY_ID;
        row.scope = Some(PAPER_SCOPE);
        row.event = None;
        row.field = "active_tab_id";
    });
    assert_finds(
        &rows,
        &Drift::ReadbackOutOfReach {
            capability: TOAST.to_owned(),
            profile: authority::ANNOTATOR_PROFILE_ID.to_owned(),
        },
    );
}

/// An optional row a grant reaches says how the transport suite replays it:
/// a row docked with no sample and no stateful marker is a call that test
/// would never make.
#[test]
fn a_reachable_optional_row_with_no_replay_is_drift() {
    let rows = with_row(SETTINGS, |row| row.replay = None);
    assert_finds(
        &rows,
        &Drift::Unreplayed {
            capability: SETTINGS.to_owned(),
        },
    );
}

/// A sample the descriptor's input schema refuses would be refused on its
/// input, before the key: the replay would prove nothing.
#[test]
fn a_replay_sample_the_input_schema_refuses_is_drift() {
    let rows = with_row(SETTINGS, |row| {
        row.replay = Some(Replay::Sample {
            version: 1,
            expect: Expect::Stays,
            input: r#"{"slot": 1}"#,
        });
    });
    let findings = drift(&rows, contract().capabilities());
    assert!(
        findings.iter().any(|finding| matches!(
            finding,
            Drift::SampleRefused { capability, .. } if capability == SETTINGS
        )),
        "expected a refused sample among {findings:?}"
    );
}

/// The schema walk, on a schema written here rather than generated: `$ref`
/// into `$defs`, an optional wrapped in `anyOf`, and arrays by `items`.
#[test]
fn the_schema_walk_follows_refs_optionals_and_arrays() {
    let schema = json!({
        "type": "object",
        "properties": {
            "tabs": { "type": "array", "items": { "$ref": "#/$defs/Tab" } },
            "note": { "anyOf": [{ "$ref": "#/$defs/Note" }, { "type": "null" }] }
        },
        "$defs": {
            "Tab": {
                "type": "object",
                "properties": { "label": { "type": "string" } }
            },
            "Note": {
                "type": "object",
                "properties": { "text": { "type": "string" } }
            }
        }
    });
    assert!(schema_has_path(&schema, "tabs[].label"));
    assert!(schema_has_path(&schema, "note.text"));
    assert!(
        !schema_has_path(&schema, "tabs.label"),
        "an array is not an object"
    );
    assert!(!schema_has_path(&schema, "tabs[].name"));
    assert!(!schema_has_path(&schema, "missing"));
}

/// A sample's placeholders stand for whole JSON values; a `{` opening an
/// object is left alone, and a name outside the whitelist is refused rather
/// than sent.
#[test]
fn a_sample_fills_only_the_whitelisted_placeholders() {
    let facts = probe_facts();
    let cases: [(&str, &str, Result<serde_json::Value, &str>); 10] = [
        (
            "constant",
            r#"{"on": {"nested": true}}"#,
            Ok(json!({ "on": { "nested": true } })),
        ),
        (
            "tab and pane",
            r#"{"tab_id": {tab_id}, "pane_id": {pane_id}}"#,
            Ok(json!({ "tab_id": "1", "pane_id": "1" })),
        ),
        (
            "anchors",
            r#"{"anchors": {anchors}}"#,
            Ok(json!({ "anchors": facts.anchors })),
        ),
        (
            "one anchor, inside an array",
            r#"{"anchors": [{anchor}]}"#,
            Ok(json!({ "anchors": [facts.anchor] })),
        ),
        (
            "chart anchors",
            r#"{"anchors": {chart_anchors}}"#,
            Ok(json!({ "anchors": facts.chart_anchors })),
        ),
        (
            "chart corners",
            r#"{"anchors": {chart_corners}}"#,
            Ok(json!({ "anchors": facts.chart_corners })),
        ),
        (
            "level anchors",
            r#"{"anchors": {level_anchors}}"#,
            Ok(json!({ "anchors": facts.level_anchors })),
        ),
        (
            "feed",
            r#"{"feed": {feed_id}}"#,
            Ok(json!({ "feed": "binance" })),
        ),
        (
            "unknown name",
            r#"{"slot": {slot_id}}"#,
            Err("`{slot_id}` is not a sample placeholder"),
        ),
        ("not JSON", r#"{"on": }"#, Err("is not JSON")),
    ];
    for (name, input, expected) in cases {
        match (facts.fill(input), expected) {
            (Ok(filled), Ok(wanted)) => assert_eq!(filled, wanted, "{name}"),
            (Err(error), Err(wanted)) => {
                assert!(error.to_string().contains(wanted), "{name}: {error}")
            }
            (got, wanted) => panic!("{name}: got {got:?}, wanted {wanted:?}"),
        }
    }
}
