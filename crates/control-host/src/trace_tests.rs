use quantick_control::error::codes;
use serde_json::json;

use super::*;

fn entry(sequence: u64, elapsed_ms: i64) -> TraceEntry {
    TraceEntry {
        trace_version: TRACE_VERSION,
        replay_elapsed_ms: elapsed_ms,
        sequence: WireU64::new(sequence),
        actor_kind: ActorKind::HumanUi,
        client_name: "quantick-ui".to_owned(),
        capability_id: CapabilityId::new("attention.mark.create").unwrap(),
        capability_version: 1,
        canonical_input: json!({}),
        expected_revisions: Vec::new(),
        result_code: None,
        result_digest: None,
    }
}

#[test]
fn intents_and_results_pair_up_and_an_unfinished_intent_is_reported() {
    let directory = crate::scratch::ScratchDir::new("control-trace");
    let session = directory.join("WINJ26-2026-03-16.csv");
    std::fs::write(&session, "# not read by the trace\n").unwrap();

    let mut trace = ReplayTraceFile::open(&session).unwrap();
    assert_eq!(
        trace.path(),
        directory.join("WINJ26-2026-03-16.csv.control-trace.jsonl")
    );
    trace.append_intent(&entry(1, 5_000)).unwrap();
    let mut done = entry(1, 5_000);
    done.result_code = Some(ErrorCode::new(codes::INVALID_REQUEST).unwrap());
    done.result_digest = result_digest(&json!({"sequence": "7"}));
    trace.append_result(&done).unwrap();
    // A second intent, never completed.
    trace.append_intent(&entry(2, 9_000)).unwrap();
    drop(trace);

    let replay = TraceReplay::load(&session).unwrap();
    assert_eq!(replay.completed.len(), 1);
    assert_eq!(replay.completed[0].sequence.get(), 1);
    assert_eq!(
        replay.completed[0].result_code.as_ref().unwrap().as_str(),
        codes::INVALID_REQUEST
    );
    assert_eq!(replay.incomplete, vec![2]);
    assert!(
        !replay.is_complete(),
        "an unfinished intent is not a fixture"
    );

    let none = TraceReplay::load(&directory.join("never-recorded.csv")).unwrap();
    assert!(none.is_complete());
    assert!(none.completed.is_empty());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_live_session_has_no_trace_and_refuses_nothing() {
    let mut none = NoTrace;
    none.append_intent(&entry(1, 0)).unwrap();
    none.append_result(&entry(1, 0)).unwrap();
}

#[test]
fn a_result_pairs_with_the_latest_intent_of_its_sequence() {
    let directory = crate::scratch::ScratchDir::new("control-trace");
    let session = directory.join("WINJ26-2026-03-17.csv");
    std::fs::write(&session, "# not read by the trace\n").unwrap();

    // Run 1 died between its intent and its result; run 2, numbering
    // from 2 again, took a different mark and finished it.
    let mut trace = ReplayTraceFile::open(&session).unwrap();
    let mut abandoned = entry(2, 1_000);
    abandoned.canonical_input = json!({ "note": "A" });
    trace.append_intent(&abandoned).unwrap();
    let mut finished = entry(2, 4_000);
    finished.canonical_input = json!({ "note": "B" });
    trace.append_intent(&finished).unwrap();
    let mut result = finished.clone();
    result.result_code = Some(ErrorCode::new("control.ok").unwrap());
    trace.append_result(&result).unwrap();

    let replay = TraceReplay::load(&session).unwrap();
    assert_eq!(replay.completed.len(), 1);
    assert_eq!(replay.completed[0].canonical_input, json!({ "note": "B" }));
    assert_eq!(replay.completed[0].replay_elapsed_ms, 4_000);
    assert_eq!(
        replay.incomplete,
        vec![2],
        "run 1's intent stays unfinished"
    );
    assert_eq!(replay.max_sequence, 2);
    std::fs::remove_dir_all(&directory).unwrap();
}
