use std::path::{Path, PathBuf};

use quantick_control::id::CapabilityId;
use quantick_control_host::authority::spec_descriptor;
use quantick_control_host::trace::TraceReplay;
use serde_json::json;

use super::*;
use crate::attention::{MARK, MARK_CAPABILITY_ID, MarkInput, MarkResult, create_mark, register};
use crate::scratch::ScratchDir;
use crate::test_support::{FakeAccess, FakeTab, FakeWindow};
use crate::wire::trace_replay::{PlayingTab, ReplayPosition};

/// A mark that acts outside every replay, for the trace's refusal.
const JOURNAL_ONLY: &str = "attention.mark.journal_only";

/// The window's side of the door: the mark docked as the window docks it,
/// one tab under the pointer, and a recording whose walk is loaded.
struct Door {
    registry: ActionRegistry<FakeWindow, FakeAccess>,
    window: FakeWindow,
    access: FakeAccess,
    sequence: u64,
    walks: TraceWalks,
    _scratch: ScratchDir,
    session: PathBuf,
}

impl Door {
    fn new() -> Self {
        let mut registry = ActionRegistry::new();
        register(&mut registry).expect("the mark docks");
        let mut journal_only = spec_descriptor::<MarkInput, MarkResult>(&MARK);
        journal_only.id = CapabilityId::new(JOURNAL_ONLY).expect("a literal id is valid");
        registry
            .register_outside_replay(journal_only, create_mark::<FakeWindow, FakeAccess>)
            .expect("the journal-only mark docks");
        let scratch = ScratchDir::new("local-invoke");
        let session = scratch.join("session.qtr");
        let mut walks = TraceWalks::default();
        let mut loaded_sequence = 0;
        walks.collect_due(
            || std::iter::once(playing(&session)),
            &mut loaded_sequence,
            |_| TraceReplay::default(),
        );
        Self {
            registry,
            window: FakeWindow::new(vec![FakeTab::new(3, "WIN")]),
            access: FakeAccess::default(),
            sequence: 1,
            walks,
            _scratch: scratch,
            session,
        }
    }

    fn replaying(&self) -> Option<(PathBuf, i64)> {
        Some((self.session.clone(), 250))
    }

    fn prepare(
        &mut self,
        capability_id: &str,
        input: Value,
        origin: ActionOrigin,
        replaying: Option<(PathBuf, i64)>,
    ) -> Result<Prepared<FakeWindow, FakeAccess>, ControlError> {
        prepare(
            &self.registry,
            &self.window,
            LocalCall {
                capability_id,
                capability_version: 1,
                input,
                origin,
            },
            replaying,
            &mut self.sequence,
            Some(window_actor),
        )
    }

    /// Run the handler the way the window does, between the two phases.
    fn run(&mut self, prepared: Prepared<FakeWindow, FakeAccess>) -> Result<Value, ControlError> {
        let outcome = (prepared.action.handler)(
            &mut self.window,
            &mut self.access,
            &prepared.actor,
            &prepared.input,
        );
        let (outcome, recorded) = finish(prepared, outcome, &mut self.walks);
        recorded.expect("the result line is written");
        outcome
    }

    fn trace(&self) -> TraceReplay {
        TraceReplay::load(&self.session).expect("the trace reads back")
    }

    fn walked(&mut self) -> usize {
        self.walks
            .get_mut(&self.session)
            .expect("the recording's walk is loaded")
            .entries
            .len()
    }
}

fn playing(session_path: &Path) -> PlayingTab<'_> {
    PlayingTab {
        tab_id: 1,
        session_path,
        position: ReplayPosition {
            elapsed_ms: 0,
            rewinds: 0,
            rewind_target_elapsed_ms: 0,
        },
    }
}

fn window_actor(actor_kind: ActorKind, reason: Option<String>) -> ActorContext {
    ActorContext {
        actor_kind,
        reason,
        ..FakeWindow::trader()
    }
}

fn replayed() -> ActionOrigin {
    ActionOrigin::TraceReplay(Box::new(RecordedActor {
        actor_kind: ActorKind::Agent,
        client_name: "recorded agent".to_owned(),
    }))
}

#[test]
fn the_intent_is_on_the_trace_before_the_handler_runs_and_the_result_after() {
    let mut door = Door::new();
    let replaying = door.replaying();
    let prepared = door
        .prepare(
            MARK_CAPABILITY_ID,
            json!({ "note": "here" }),
            ActionOrigin::Human,
            replaying,
        )
        .expect("prepared");
    assert_eq!(prepared.input["target_source"], "pointer", "resolved first");
    assert_eq!(door.trace().incomplete, vec![1], "the intent alone");
    assert!(door.access.events.is_empty(), "nothing ran yet");

    door.run(prepared).expect("marked");
    let trace = door.trace();
    assert!(trace.is_complete());
    let entry = &trace.completed[0];
    assert_eq!(entry.result_code.as_ref().unwrap().as_str(), "control.ok");
    assert!(entry.result_digest.is_some());
    assert_eq!(entry.replay_elapsed_ms, 250);
    assert_eq!(entry.actor_kind, ActorKind::HumanUi);
    assert_eq!(entry.canonical_input["target_source"], "pointer");
    assert_eq!(door.walked(), 1, "the walk learns the action this pass");
}

#[test]
fn a_replayed_entry_is_validated_against_canonical_and_never_re_recorded() {
    let mut door = Door::new();
    let canonical = door
        .prepare(
            MARK_CAPABILITY_ID,
            json!({ "note": "here" }),
            ActionOrigin::Human,
            None,
        )
        .expect("resolved")
        .input;

    let raw = door.prepare(
        MARK_CAPABILITY_ID,
        json!({ "note": "here" }),
        replayed(),
        door.replaying(),
    );
    assert_eq!(
        raw.err().expect("an unresolved entry").code.as_str(),
        codes::INVALID_REQUEST
    );
    let resolved_by_hand = door.prepare(
        MARK_CAPABILITY_ID,
        canonical.clone(),
        ActionOrigin::Human,
        None,
    );
    assert_eq!(
        resolved_by_hand
            .err()
            .expect("the caller's schema")
            .code
            .as_str(),
        codes::INVALID_REQUEST
    );

    let replaying = door.replaying();
    let prepared = door
        .prepare(MARK_CAPABILITY_ID, canonical.clone(), replayed(), replaying)
        .expect("a resolved entry replays");
    assert_eq!(prepared.input, canonical, "replayed as recorded");
    assert_eq!(prepared.actor.actor_kind, ActorKind::Automation);
    assert_eq!(prepared.actor.reason.as_deref(), Some(REPLAYED_REASON));
    assert_eq!(
        prepared.replayed_author(),
        Some(RecordedActor {
            actor_kind: ActorKind::Agent,
            client_name: "recorded agent".to_owned(),
        })
    );
    let result = door.run(prepared).expect("replayed");
    assert_eq!(result["target_source"], "replayed");
    assert_eq!(door.trace(), TraceReplay::default(), "nothing re-recorded");
    assert_eq!(door.walked(), 0);
}

#[test]
fn an_output_the_schema_refuses_is_recorded_with_its_error_code() {
    let mut door = Door::new();
    let replaying = door.replaying();
    let prepared = door
        .prepare(
            MARK_CAPABILITY_ID,
            json!({}),
            ActionOrigin::Human,
            replaying,
        )
        .expect("prepared");
    let (outcome, recorded) = finish(prepared, Ok(json!({})), &mut door.walks);
    recorded.expect("the result line is written");
    assert_eq!(
        outcome.expect_err("the output schema").code.as_str(),
        codes::INVALID_REQUEST
    );
    let entry = &door.trace().completed[0];
    assert_eq!(
        entry.result_code.as_ref().unwrap().as_str(),
        codes::INVALID_REQUEST
    );
    assert_eq!(entry.result_digest, None);
}

#[test]
fn the_sequence_is_monotonic_across_calls() {
    let mut door = Door::new();
    for _ in 0..2 {
        let replaying = door.replaying();
        let prepared = door
            .prepare(
                MARK_CAPABILITY_ID,
                json!({}),
                ActionOrigin::Human,
                replaying,
            )
            .expect("prepared");
        door.run(prepared).expect("marked");
    }
    let sequences: Vec<u64> = door
        .trace()
        .completed
        .iter()
        .map(|entry| entry.sequence.get())
        .collect();
    assert_eq!(sequences, vec![1, 2]);
    assert_eq!(door.sequence, 3);
}

/// Every refusal returns before the sequence advances or the trace opens.
#[test]
fn a_refused_call_spends_no_sequence_and_writes_no_trace() {
    let cases: [(&str, &str, Value, ActionOrigin, bool, &str); 4] = [
        (
            "no process identity",
            MARK_CAPABILITY_ID,
            json!({}),
            ActionOrigin::Human,
            false,
            codes::CAPABILITY_UNAVAILABLE,
        ),
        (
            "unknown capability",
            "attention.unknown",
            json!({}),
            ActionOrigin::Human,
            true,
            codes::CAPABILITY_UNKNOWN,
        ),
        (
            "a trace replaying an action no trace holds",
            JOURNAL_ONLY,
            json!({}),
            replayed(),
            true,
            codes::CAPABILITY_UNAVAILABLE,
        ),
        (
            "input the caller's schema refuses",
            MARK_CAPABILITY_ID,
            json!({ "note": 1 }),
            ActionOrigin::Human,
            true,
            codes::INVALID_REQUEST,
        ),
    ];
    for (row, capability_id, input, origin, identity, code) in cases {
        let mut door = Door::new();
        let refused = prepare(
            &door.registry,
            &door.window,
            LocalCall {
                capability_id,
                capability_version: 1,
                input,
                origin,
            },
            door.replaying(),
            &mut door.sequence,
            identity.then_some(window_actor),
        );
        assert_eq!(refused.err().expect(row).code.as_str(), code, "{row}");
        assert_eq!(door.sequence, 1, "{row}: no sequence spent");
        assert_eq!(door.trace(), TraceReplay::default(), "{row}: no trace");
    }
}

#[test]
fn a_launch_hook_is_never_recorded_and_a_remote_actor_is_the_connection_s() {
    let mut door = Door::new();
    let agent = ActorContext {
        actor_kind: ActorKind::Agent,
        client_name: "connected agent".to_owned(),
        ..FakeWindow::trader()
    };

    let replaying = door.replaying();
    let hook = door
        .prepare(
            MARK_CAPABILITY_ID,
            json!({}),
            ActionOrigin::LaunchHook(Box::new(agent.clone())),
            replaying,
        )
        .expect("hook prepared");
    assert_eq!(hook.actor, agent);
    door.run(hook).expect("hook marked");
    assert_eq!(door.trace(), TraceReplay::default(), "a hook is not traced");

    let replaying = door.replaying();
    let remote = door
        .prepare(
            MARK_CAPABILITY_ID,
            json!({}),
            ActionOrigin::Remote(Box::new(agent.clone())),
            replaying,
        )
        .expect("remote prepared");
    assert_eq!(
        remote.actor, agent,
        "the connection's actor, not the window's"
    );
    assert_eq!(remote.replayed_author(), None);
    door.run(remote).expect("remote marked");
    let trace = door.trace();
    assert_eq!(trace.completed[0].client_name, "connected agent");
    assert_eq!(trace.completed[0].actor_kind, ActorKind::Agent);
    assert_eq!(door.walked(), 1);
}
