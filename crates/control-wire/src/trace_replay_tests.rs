//! The trace walk over tabs that share a recording.

use quantick_control::envelope::ActorKind;
use quantick_control::id::CapabilityId;
use quantick_control::wire::WireU64;
use quantick_control_host::trace::TRACE_VERSION;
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
fn two_tabs_on_the_same_recording_share_one_trace_walk() {
    let session = Path::new("recordings/WINJ26-2026-03-16.csv");
    let position = ReplayPosition {
        elapsed_ms: 10_000,
        rewinds: 0,
        rewind_target_elapsed_ms: 0,
    };
    let tabs = [1, 2].map(|tab_id| PlayingTab {
        tab_id,
        session_path: session,
        position,
    });
    let mut walks = TraceWalks::default();
    let mut next_trace_sequence = 1;
    let mut loads = 0;
    let mut injected = Vec::new();
    for _frame in 0..3 {
        injected.extend(walks.collect_due(
            || tabs.iter().copied(),
            &mut next_trace_sequence,
            |_| {
                loads += 1;
                TraceReplay {
                    completed: vec![entry(7, 6_000)],
                    max_sequence: 7,
                    ..TraceReplay::default()
                }
            },
        ));
    }
    assert_eq!(loads, 1, "the sidecar is read once per recording");
    let sequences: Vec<u64> = injected.iter().map(|due| due.sequence.get()).collect();
    assert_eq!(sequences, [7], "one walk per recording, not one per tab");
    assert_eq!(
        next_trace_sequence, 8,
        "new sequences continue the sidecar's"
    );
}
