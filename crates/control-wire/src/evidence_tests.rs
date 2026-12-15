use std::collections::BTreeMap;

use super::*;

fn instance() -> InstanceId {
    InstanceId::from_bytes([7; 16])
}

/// The operator's own words do not travel in a bundle.
///
/// The projections strip user text before it reaches a snapshot, but a
/// bundle also embeds a page of the *journal*, and the journal records
/// prose verbatim — the note a trader typed at a mark, the message an
/// assistant sent, the words on a label.
#[test]
fn the_event_page_a_bundle_carries_holds_no_operator_prose() {
    let mut payload = json!({
        "target": { "pane_id": "3" },
        "note": "the absorption I keep seeing here",
        "annotation": { "text": "supply", "tool_id": "text" },
        "nested": [{ "message": "look at this" }],
    });
    redact_prose_value(&mut payload);

    let encoded = payload.to_string();
    for prose in ["the absorption", "supply", "look at this"] {
        assert!(!encoded.contains(prose), "`{prose}` survived in {encoded}");
    }
    // Redacted, and saying so — a withheld note reads differently from a
    // mark that never had one.
    assert_eq!(payload["note"]["redacted"], true);
    assert_eq!(payload["annotation"]["text"]["redacted"], true);
    assert_eq!(payload["nested"][0]["message"]["redacted"], true);
    // And everything that is not prose is untouched.
    assert_eq!(payload["target"]["pane_id"], "3");
    assert_eq!(payload["annotation"]["tool_id"], "text");
}

#[test]
fn editor_source_and_diagnostics_are_redacted_from_bundles() {
    let mut payload = json!({"script_editor": {
        "document": {"source": "plot(private_signal)", "title": "Private script"},
        "diagnostics": "Unknown private_signal at line 1", "revision": "4",
    }});
    redact_prose_value(&mut payload);
    assert!(!payload.to_string().contains("private_signal"));
    assert_eq!(
        payload["script_editor"]["document"]["source"]["redacted"],
        true
    );
    assert_eq!(payload["script_editor"]["diagnostics"]["redacted"], true);
    assert_eq!(payload["script_editor"]["revision"], "4");
}

#[test]
fn picker_event_bundle_redacts_search_and_script_names_preserving_navigation() {
    use crate::indicator_picker::{PickerAction, PickerInput, request, result};
    use quantick_stores::{
        indicator_picker::Picker,
        script_library::{ScriptEntry, ScriptOrigin},
    };
    let scripts = ["Private setup alpha.pine", "Private setup beta.pine"].map(|name| ScriptEntry {
        name: name.into(),
        origin: ScriptOrigin::Embedded(""),
    });
    let mut picker = Picker::default();
    picker.open((7, 19));
    let input = PickerInput {
        operation: PickerAction::Search {
            query: "Private setup".into(),
            category: "scripts".into(),
        },
        offset: 0,
        limit: 1,
    };
    picker.apply((7, 19), request(&input).unwrap());
    let result = result(&picker, picker.entries(&scripts), &input);
    // This is the exact nested payload emitted by the picker control handler.
    let mut payload = json!({"indicator_picker": result});
    redact_prose_value(&mut payload);
    let state = &payload["indicator_picker"];
    assert_eq!(state["query"]["redacted"], true);
    assert_eq!(state["entries"][0]["name"]["redacted"], true);
    assert!(!payload.to_string().contains("Private setup"));
    assert_eq!(state["open"], true);
    assert_eq!(state["tab_id"], "7");
    assert_eq!(state["pane_id"], "19");
    assert_eq!(state["category"], "scripts");
    assert_eq!(state["entries"][0]["id"], "script.0");
    assert_eq!(state["entries"][0]["category"], "scripts");
    assert_eq!(state["total"], 2);
    assert_eq!(state["next_offset"], 1);
}

/// Every bundle embeds the build identity, a page of the journal and the
/// effective configuration, so every bundle needs their scopes, however few
/// were named: a connection refused `observe.events` must not read the
/// journal by asking for a bundle of `system.info`.
#[test]
fn a_bundle_requires_the_scopes_it_always_embeds() {
    let aggregated = source_scopes(std::iter::empty(), false);
    for always in ["observe.system", "observe.events", "observe.market"] {
        assert!(
            aggregated.contains(&permission(always)),
            "`{always}` is in every bundle: {aggregated:?}"
        );
    }
}

struct FixedClock;

impl quantick_control_host::clock::HostClock for FixedClock {
    fn unix_ms(&self) -> i64 {
        NOW_MS
    }

    fn monotonic(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

const NOW_MS: i64 = 1_700_000_000_000;

fn config(extra: Value) -> AppConfig {
    let mut config = json!({ "default_feed": "fake", "default_symbol": "FAKE", "feeds": [] });
    config
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(config).expect("a valid config")
}

/// The manifest of a bundle naming `named` out of the two scopes registered,
/// assembled the way the window assembles a capture without an image.
fn bundle_naming(named: &str) -> EvidenceManifest {
    use quantick_control::{id::ModuleId, registry::ModuleDescriptor};
    let mut projections = quantick_control_host::projection::ProjectionRegistry::<()>::new(
        std::sync::Arc::new(FixedClock),
    );
    let module = || ModuleId::new("quote").unwrap();
    let descriptor = ModuleDescriptor {
        id: module(),
        title: "Quote".to_owned(),
        description: "Quote.".to_owned(),
    };
    projections.register_module(descriptor, |_| 0_u64).unwrap();
    for scope in ["quote.price", "quote.size"] {
        let id = SnapshotScopeId::new(scope).unwrap();
        (projections.register_scope(id, module(), 1, scope, scope, &["observe"], |_, _| 0_u64))
            .unwrap();
    }
    let named = [SnapshotScopeId::new(named).unwrap()];
    let snapshot = projections.capture(&(), &instance(), &named).unwrap();
    let (journal, _ticks) = EventJournal::new();
    let (configuration, mut pending_gaps) = redact_configuration(&config(json!({})));
    pending_gaps.push(screenshot_gap("not_requested"));
    let store = EvidenceStore::new();
    let capture = EvidenceCapture {
        evidence_id: EvidenceId::from_bytes([1; 16]),
        resource_id: ResourceId::from_bytes([2; 16]),
        instance_id: instance(),
        session: SessionIdentity {
            session_id: ProcessNonce::from_bytes([3; 16]),
            process_started_at_unix_ms: NOW_MS,
        },
        snapshot,
        events: recent_events(&journal, &instance(), None).unwrap(),
        system: quantick_control_host::system::snapshot(
            quantick_control_host::system::BuildIdentity {
                application_version: "test",
                git_commit: None,
            },
        ),
        configuration,
        screenshot: None,
        pending_gaps,
        source_scopes: source_scopes(std::iter::empty(), false),
        store_epoch: store.epoch(),
        store,
        captured_at_unix_ms: NOW_MS,
    };
    capture.into_manifest().unwrap().0
}

/// A bundle says what it left out, in codes a client can branch on rather
/// than sentences it would have to read.
#[test]
fn an_evidence_bundle_names_what_it_omitted_and_why_as_codes_not_prose() {
    let coverage = bundle_naming("quote.price").coverage;
    assert!(
        !coverage.complete,
        "a bundle is never the whole session and never claims to be"
    );
    assert_eq!(
        coverage.omitted_scopes,
        [SnapshotScopeId::new("quote.size").unwrap()],
        "every registered scope the caller did not name is listed"
    );
    let reasons: Vec<(&str, &str)> = (coverage.not_captured.iter())
        .map(|gap| (gap.subject.as_str(), gap.reason.as_str()))
        .collect();
    for expected in [
        ("diagnostic_logs", "not_captured_in_this_tier"),
        // Two claims with two answers: the journal is stripped by key
        // whatever the grant; a projection may publish the trader's words
        // under its own scope, and this capture did not ask for it.
        ("user_authored_text_in_events", "redacted_by_payload_key"),
        (
            "user_authored_text_in_projections",
            "redacted_by_projection_policy",
        ),
        ("configuration_paths", "redacted_path_values"),
        ("disk_export", "cockpit_tier_capability"),
        ("screenshot", "not_requested"),
    ] {
        assert!(
            reasons.contains(&expected),
            "{expected:?} is missing from {reasons:?}"
        );
    }
    for (subject, reason) in &reasons {
        assert!(
            (reason.chars()).all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "`{subject}` reports a rendered sentence rather than a code: `{reason}`"
        );
    }
}

/// The events a bundle carries are the ones around the capture, not the
/// oldest the journal still holds, and the cursor carries on from there.
#[test]
fn a_bundle_carries_the_events_around_the_capture_not_the_oldest_it_holds() {
    let (mut journal, _ticks) = EventJournal::new();
    for index in 0..32 {
        let event = quantick_control_host::journal::NewEvent {
            module_id: quantick_control::id::ModuleId::new("test").unwrap(),
            kind: quantick_control::id::EventKind::new("test.recorded").unwrap(),
            actor: None,
            payload: json!({ "index": index }),
        };
        journal.record(event, NOW_MS);
    }
    let next = journal.bounds().next_sequence.get();
    let page = recent_events(&journal, &instance(), Some(4)).unwrap();
    let sequences: Vec<u64> = page.events.iter().map(|e| e.sequence.get()).collect();
    assert_eq!(
        sequences,
        (next - 4..next).collect::<Vec<_>>(),
        "the page ends at the newest event the journal held, not at its oldest"
    );
    assert_eq!(
        page.next_cursor.next_sequence.get(),
        next,
        "and the cursor carries on from the capture instant"
    );
}

/// What the configuration section carries instead of a path, a command or
/// the bind host: the fact that each is set.
#[test]
fn redacted_configuration_keeps_facts_not_values() {
    const PATH: &str = "C:/Users/CANARYUSERqzx/Documents/quantick-trades";
    const COMMAND: &str = "C:/Users/CANARYUSERqzx/bridge/quantick_bridge.py";
    let (configuration, gaps) = redact_configuration(&config(json!({
        "metatrader": { "bridge_command": ["python", COMMAND], "listen_addr": "192.168.7.31:9100" },
        "paper": { "trades_dir": PATH },
    })));
    let published = json!({ "configuration": configuration, "gaps": gaps }).to_string();
    for canary in [PATH, COMMAND, "CANARYUSERqzx", "192.168.7.31"] {
        assert!(
            !published.contains(canary),
            "`{canary}` reached {published}"
        );
    }
    assert!(configuration.paper.trades_dir_configured);
    let metatrader = &configuration.metatrader;
    assert!(metatrader.bridge_command_configured);
    assert_eq!(metatrader.listen_port, Some(9100));
    assert!(!metatrader.listen_host_is_loopback);
    for key in [
        "paper.trades_dir",
        "metatrader.bridge_command",
        "metatrader.listen_addr.host",
    ] {
        assert!(
            configuration.redacted_keys.iter().any(|k| k == key),
            "{key}"
        );
    }
}

/// Meeting the budget is reported; *not* meeting it is not.
///
/// The check used to run at the top of the walk, so a scope that found
/// exactly its budget and still had a scalar queued reported that fields
/// had been dropped when none had — a false statement in the section whose
/// whole job is honesty about what is missing.
#[test]
fn a_coverage_walk_that_fits_exactly_does_not_claim_it_truncated() {
    let scope = json!({
        "first": { "available": false, "reason": "one" },
        "second": { "available": false, "reason": "two" },
        "plenty": "of other nodes",
        "more": [1, 2, 3],
    });
    let mut found = Vec::new();
    let mut truncated = false;
    walk_unavailable("/snapshot", &scope, 2, &mut found, &mut truncated);
    assert_eq!(found.len(), 2);
    assert!(
        !truncated,
        "both fields fit, so nothing was dropped and nothing should say so"
    );
}

/// The renderer a bundle names is the renderer the build links.
///
/// The feature is chosen in a manifest and is invisible to this crate as a
/// `cfg`, so the constant is checked against that manifest — the repo's own
/// answer for a rule the compiler cannot see. Switching to `wgpu` without
/// touching the constant would have every bundle blame the wrong backend.
///
/// The manifest to read is the workspace root's, not this crate's: every
/// third-party version and feature set is stated once under
/// `[workspace.dependencies]`, so `crates/ui-egui/Cargo.toml` now says only
/// `eframe = { workspace = true }`. Aimed at the crate manifest this test
/// does not quietly pass — both `expect`s still find something, and the
/// assertion below fails naming what it read instead, which is how the
/// move was caught.
#[test]
fn the_reported_graphics_backend_is_the_one_the_manifest_selects() {
    let manifest = include_str!("../../../Cargo.toml");
    let eframe = manifest
        .split("eframe = ")
        .nth(1)
        .expect("the workspace manifest depends on eframe");
    let features = eframe
        .split_once(']')
        .expect("the eframe workspace dependency lists features")
        .0;
    assert!(
        features.contains(&format!("\"{GRAPHICS_BACKEND}\"")),
        "the bundle reports `{GRAPHICS_BACKEND}` but the manifest selects: {features}"
    );
    // And only that one, or a bundle naming a single renderer is guessing.
    assert!(
        !features.contains("\"wgpu\""),
        "the manifest selects a second renderer, so the reported backend is \
             ambiguous: {features}"
    );
}

/// The bind address explains a bridge failure without naming the network
/// the user is on.
#[test]
fn a_listen_address_reduces_to_a_port_and_whether_it_is_loopback() {
    assert_eq!(split_listen_addr("127.0.0.1:9100"), (Some(9100), true));
    assert_eq!(split_listen_addr("localhost:9100"), (Some(9100), true));
    assert_eq!(split_listen_addr("[::1]:9100"), (Some(9100), true));
    assert_eq!(split_listen_addr("192.168.1.20:9100"), (Some(9100), false));
    assert_eq!(split_listen_addr("nonsense"), (None, false));
}

/// Every field the walk reports is one a projection said it could not
/// fill, found by the shape rather than by a list this module keeps — and
/// a field that *is* available never appears.
#[test]
fn the_coverage_walk_finds_unavailable_fields_by_shape_and_names_their_pointer() {
    let scope = json!({
        "coverage": { "available": false, "reason": "regions_not_enumerated" },
        "controls": [
            { "bounds_availability": { "available": true } },
            { "bounds_availability": { "available": false, "reason": "bounds_not_recorded" } },
        ],
    });
    let mut found = Vec::new();
    let mut truncated = false;
    walk_unavailable(
        "/snapshot/scopes/scene.controls/value",
        &scope,
        MAX_UNAVAILABLE_FIELDS,
        &mut found,
        &mut truncated,
    );
    found.sort();
    assert!(!truncated);
    assert_eq!(
        found,
        vec![
            EvidenceUnavailableField {
                pointer: "/snapshot/scopes/scene.controls/value/controls/1/bounds_availability"
                    .to_owned(),
                reason: "bounds_not_recorded".to_owned(),
            },
            EvidenceUnavailableField {
                pointer: "/snapshot/scopes/scene.controls/value/coverage".to_owned(),
                reason: "regions_not_enumerated".to_owned(),
            },
        ]
    );
}

/// The bound is a backstop, and meeting it is reported rather than hidden.
#[test]
fn a_coverage_walk_that_meets_its_bound_says_so() {
    let scope = Value::Array(
        (0..MAX_UNAVAILABLE_FIELDS + 8)
            .map(|index| json!({ "available": false, "reason": format!("reason_{index}") }))
            .collect(),
    );
    let mut found = Vec::new();
    let mut truncated = false;
    walk_unavailable(
        "/snapshot",
        &scope,
        MAX_UNAVAILABLE_FIELDS,
        &mut found,
        &mut truncated,
    );
    assert!(truncated);
    assert_eq!(found.len(), MAX_UNAVAILABLE_FIELDS);
}

/// One noisy scope does not cost the others their coverage.
///
/// The scene reports "bounds are not recorded" on nearly every control it
/// names, so a shared budget spent in key order would fill the whole
/// report from that one scope and drop the real gaps of everything sorting
/// after it — which, alphabetically, is most of the registry.
#[test]
fn a_noisy_scope_cannot_spend_another_scopes_share_of_the_coverage_report() {
    let noisy = Value::Array(
        (0..MAX_UNAVAILABLE_FIELDS * 4)
            .map(|index| json!({ "available": false, "reason": format!("noise_{index}") }))
            .collect(),
    );
    let snapshot = SerializedSnapshotCapture {
        window_id: None,
        instance_id: instance(),
        capture_revision: WireU64::new(1),
        captured_at_unix_ms: 0,
        module_revisions: Vec::new(),
        capture_elapsed_us: WireU64::new(0),
        capture_budget_us: WireU64::new(0),
        capture_within_budget: true,
        omitted_scopes: Vec::new(),
        scopes: BTreeMap::from([
            (
                SnapshotScopeId::new("aaa.noisy").unwrap(),
                scope_value(noisy),
            ),
            (
                SnapshotScopeId::new("zzz.quiet").unwrap(),
                scope_value(json!({ "available": false, "reason": "the_one_that_matters" })),
            ),
        ]),
    };

    let (found, truncated) = collect_unavailable_fields(&snapshot);
    assert!(truncated, "the noisy scope spent its share and says so");
    assert!(
        found
            .iter()
            .any(|field| field.reason == "the_one_that_matters"),
        "and the quiet scope's own gap survived: {found:?}"
    );
    assert!(found.len() <= MAX_UNAVAILABLE_FIELDS);
}

fn scope_value(value: Value) -> quantick_control_host::projection::SerializedScope {
    quantick_control_host::projection::SerializedScope {
        module_id: quantick_control::id::ModuleId::new("test").unwrap(),
        schema_version: 1,
        value,
    }
}
