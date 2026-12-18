use quantick_control::{
    envelope::RequestEnvelope, error::codes, handshake::CURRENT_PROTOCOL_VERSION, id::RequestId,
};
use serde_json::{Value, json};

use super::*;

const NOW: i64 = 1_700_000_000_000;

fn store() -> Arc<IdempotencyStore> {
    Arc::new(IdempotencyStore::default())
}

fn principal(byte: u8) -> PrincipalId {
    PrincipalId::from_bytes([byte; 16])
}

fn instance() -> InstanceId {
    InstanceId::from_bytes([7; 16])
}

fn envelope(request_id: &str, key: Option<&str>, payload: Value) -> RequestEnvelope {
    RequestEnvelope {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        request_id: RequestId::new(request_id).expect("test request ID is valid"),
        instance_id: instance(),
        capability_id: CapabilityId::new("layout.pane.move").expect("static ID is valid"),
        capability_version: 1,
        expected_revisions: Vec::new(),
        idempotency_key: key
            .map(|key| IdempotencyKey::new(key.to_owned()).expect("test idempotency key is valid")),
        dry_run: false,
        reason: None,
        payload,
    }
}

fn success(envelope: &RequestEnvelope, result: Value) -> ResponseEnvelope {
    rebuild(envelope, Vec::new(), ResponseOutcome::Success { result })
}

fn ticket_for(envelope: &RequestEnvelope, principal_byte: u8) -> IdempotencyTicket {
    IdempotencyStore::ticket(&instance(), &principal(principal_byte), envelope)
        .expect("a well-formed envelope has a ticket")
        .expect("the envelope carries a key")
}

/// One complete call, in the order the gateway makes it: admit, and if the
/// call is let through, record its answer and release the key by dropping
/// the ticket. `Some` is the answer the store gave without the application
/// ever seeing the request.
fn serve(
    store: &Arc<IdempotencyStore>,
    envelope: &RequestEnvelope,
    principal_byte: u8,
    response: &ResponseEnvelope,
    now_unix_ms: i64,
) -> Option<ResponseEnvelope> {
    let mut ticket = ticket_for(envelope, principal_byte);
    if let Some(answered) = IdempotencyStore::admit(store, &mut ticket, envelope, now_unix_ms) {
        return Some(answered);
    }
    store.record(&ticket, response, now_unix_ms);
    None
}

#[test]
fn an_envelope_without_a_key_has_no_ticket() {
    let request = envelope("no-key", None, json!({ "tab": 1 }));
    assert!(
        IdempotencyStore::ticket(&instance(), &principal(1), &request)
            .expect("a well-formed envelope has a ticket")
            .is_none()
    );
}

#[test]
fn the_same_key_and_input_replays_the_recorded_result() {
    let store = store();
    let first = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    assert!(
        serve(
            &store,
            &first,
            1,
            &success(&first, json!({ "moved": true })),
            NOW
        )
        .is_none(),
        "the first call reaches the application"
    );

    let second = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    let replayed = serve(
        &store,
        &second,
        1,
        &success(&second, json!({ "moved": "again" })),
        NOW,
    )
    .expect("the second call is answered from the store");
    assert_eq!(
        replayed.outcome,
        ResponseOutcome::Success {
            result: json!({ "moved": true })
        },
        "the replay is the first call's answer, not a second execution"
    );
}

#[test]
fn a_replay_answers_the_request_that_asked_and_not_the_one_recorded() {
    let store = store();
    let first = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    serve(
        &store,
        &first,
        1,
        &success(&first, json!({ "moved": true })),
        NOW,
    );

    let second = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    let replayed = serve(&store, &second, 1, &success(&second, json!({})), NOW)
        .expect("the second call replays");
    assert_eq!(replayed.request_id.as_str(), "second");
    assert!(
        replayed.capture_revision.is_none(),
        "a replay captured nothing this time"
    );
}

#[test]
fn the_same_key_with_different_input_is_a_conflict() {
    let store = store();
    let first = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    serve(
        &store,
        &first,
        1,
        &success(&first, json!({ "moved": true })),
        NOW,
    );

    let second = envelope("second", Some("key-1"), json!({ "tab": 2 }));
    let answered = serve(&store, &second, 1, &success(&second, json!({})), NOW)
        .expect("a conflicting key still answers");
    let ResponseOutcome::Failure { error } = answered.outcome else {
        panic!("a conflicting key fails");
    };
    assert_eq!(error.code.as_str(), codes::IDEMPOTENCY_CONFLICT);
    assert!(!error.retryable, "retrying the same conflict cannot help");
}

#[test]
fn one_principal_cannot_replay_anothers_record() {
    let store = store();
    let first = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    serve(
        &store,
        &first,
        1,
        &success(&first, json!({ "moved": true })),
        NOW,
    );

    let stranger = envelope("stranger", Some("key-1"), json!({ "tab": 1 }));
    assert!(
        serve(&store, &stranger, 2, &success(&stranger, json!({})), NOW).is_none(),
        "a second principal presenting the same key executes its own call"
    );
}

#[test]
fn a_second_call_under_a_key_still_in_flight_is_told_to_reconcile() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let mut in_flight = ticket_for(&request, 1);
    assert!(
        IdempotencyStore::admit(&store, &mut in_flight, &request, NOW).is_none(),
        "the first call is let through"
    );

    // The retry a client sends *because* the first has not answered yet.
    let retry = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    let mut racing = ticket_for(&retry, 1);
    let answered = IdempotencyStore::admit(&store, &mut racing, &retry, NOW)
        .expect("the racing retry is answered rather than dispatched");
    let ResponseOutcome::Failure { error } = answered.outcome else {
        panic!("a racing retry is refused");
    };
    assert_eq!(error.code.as_str(), codes::REQUEST_IN_PROGRESS);
    assert!(
        !error.retryable,
        "the caller cannot know whether a later retry will still find the record"
    );
}

#[test]
fn another_principal_can_evict_a_terminal_record_so_in_flight_advice_is_not_retryable() {
    let store = store();
    let first = envelope("first", Some("oldest"), json!({}));
    let mut held = ticket_for(&first, 1);
    assert!(IdempotencyStore::admit(&store, &mut held, &first, NOW).is_none());
    let mut retry_ticket = ticket_for(&first, 1);
    let refused = IdempotencyStore::admit(&store, &mut retry_ticket, &first, NOW).unwrap();
    let ResponseOutcome::Failure { error } = refused.outcome else {
        panic!("still in flight")
    };
    assert!(!error.retryable);
    store.record(&held, &success(&first, json!({ "acted": true })), NOW);
    drop(held);
    for index in 1..CONTROL_IDEMPOTENCY_MAX_ENTRIES {
        let fill = envelope("fill", Some(&format!("fill-{index}")), json!({}));
        assert!(serve(&store, &fill, 1, &success(&fill, json!({})), NOW + 1).is_none());
    }
    let other = envelope("other", Some("other-key"), json!({}));
    assert!(serve(&store, &other, 2, &success(&other, json!({})), NOW + 2).is_none());
    // The original TTL has not elapsed, but another principal's record
    // displaced this principal's oldest result. The earlier refusal must
    // not have invited this now-unsafe retry.
    assert!(IdempotencyStore::admit(&store, &mut retry_ticket, &first, NOW + 3).is_none());
}

#[test]
fn dropping_the_ticket_frees_the_key_for_the_retry_it_invites() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let mut refused = ticket_for(&request, 1);
    assert!(IdempotencyStore::admit(&store, &mut refused, &request, NOW).is_none());
    assert_eq!(store.in_flight(), 1);
    // A dispatch that refused before acting — a full queue, say — records
    // nothing and drops its ticket.
    drop(refused);
    assert_eq!(store.in_flight(), 0, "the key is free again");

    let mut retry = ticket_for(&request, 1);
    assert!(
        IdempotencyStore::admit(&store, &mut retry, &request, NOW).is_none(),
        "the retry reaches the application, because nothing was recorded"
    );
}

#[test]
fn a_key_reused_over_different_input_while_in_flight_is_a_conflict() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let mut in_flight = ticket_for(&request, 1);
    assert!(IdempotencyStore::admit(&store, &mut in_flight, &request, NOW).is_none());

    let different = envelope("second", Some("key-1"), json!({ "tab": 2 }));
    let mut racing = ticket_for(&different, 1);
    let answered = IdempotencyStore::admit(&store, &mut racing, &different, NOW)
        .expect("a conflicting key is answered rather than dispatched");
    let ResponseOutcome::Failure { error } = answered.outcome else {
        panic!("a conflicting key fails");
    };
    assert_eq!(error.code.as_str(), codes::IDEMPOTENCY_CONFLICT);
    assert!(
        !error.retryable,
        "sending this caller back for an answer it can never get is worse than refusing it"
    );
}

/// The client was told `TIMEOUT` and the application ran the action
/// anyway. The outcome is recorded under the key it was sent with, so the
/// retry replays it instead of doing the same thing a second time.
#[test]
fn an_answer_recorded_after_a_timeout_is_what_the_retry_replays() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let mut ticket = ticket_for(&request, 1);
    assert!(IdempotencyStore::admit(&store, &mut ticket, &request, NOW).is_none());

    let timeout = rebuild(
        &request,
        Vec::new(),
        ResponseOutcome::Failure {
            error: ControlError::new(
                ErrorCode::new(codes::TIMEOUT).expect("static error code is valid"),
                "request did not complete before its deadline",
                true,
            ),
        },
    );
    store.record(&ticket, &timeout, NOW);
    assert_eq!(store.len(), 0, "a retryable answer is not the one to keep");

    store.record(&ticket, &success(&request, json!({ "moved": true })), NOW);
    drop(ticket);

    let retry = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    let replayed = serve(&store, &retry, 1, &success(&retry, json!({})), NOW)
        .expect("the retry is answered from the store");
    assert_eq!(
        replayed.outcome,
        ResponseOutcome::Success {
            result: json!({ "moved": true })
        }
    );
}

#[test]
fn a_poisoned_store_admits_nothing_rather_than_risking_a_double_effect() {
    let store = store();
    let poisoner = Arc::clone(&store);
    let _ = std::thread::spawn(move || {
        let _held = poisoner.ledger.lock().expect("the store starts readable");
        panic!("poison the ledger");
    })
    .join();

    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let mut ticket = ticket_for(&request, 1);
    let answered = IdempotencyStore::admit(&store, &mut ticket, &request, NOW)
        .expect("a store that cannot read its own history admits nothing");
    let ResponseOutcome::Failure { error } = answered.outcome else {
        panic!("a keyed call is refused rather than let through");
    };
    assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(
        !error.retryable,
        "a poisoned lock does not un-poison, so asking again cannot help"
    );
}

/// A response worker is detached and nobody joins it, so it can finish
/// after its connection closed and the sweep already ran. The record it
/// would write is one no client can ever reach.
#[test]
fn a_record_from_a_worker_that_outlived_its_connection_is_not_written() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let mut ticket = ticket_for(&request, 1);
    assert!(IdempotencyStore::admit(&store, &mut ticket, &request, NOW).is_none());

    store.forget_principal(&principal(1));
    store.record(&ticket, &success(&request, json!({ "moved": true })), NOW);

    assert_eq!(
        store.len(),
        0,
        "a record for a connection that is gone holds no slot against the cap"
    );
}

/// The cap is shared, so who loses a record when it is reached decides
/// whether one client can withdraw the guarantee another was published.
#[test]
fn a_chatty_connection_cannot_spend_another_connections_retries() {
    let store = store();
    let quiet = envelope("quiet", Some("key-quiet"), json!({ "tab": 0 }));
    serve(
        &store,
        &quiet,
        2,
        &success(&quiet, json!({ "moved": true })),
        NOW,
    );

    // One connection spends the whole cap, and its keys are all newer than
    // the quiet connection's single record — so oldest-first eviction
    // across the store would take the quiet one first.
    for index in 0..=CONTROL_IDEMPOTENCY_MAX_ENTRIES {
        let request = envelope(
            "chatty",
            Some(&format!("key-{index}")),
            json!({ "tab": index }),
        );
        let now = NOW + 1 + index as i64;
        serve(&store, &request, 1, &success(&request, json!({})), now);
    }

    let retry = envelope("retry", Some("key-quiet"), json!({ "tab": 0 }));
    assert!(
        serve(&store, &retry, 2, &success(&retry, json!({})), NOW).is_some(),
        "the quiet connection still has the guarantee it was published"
    );
}

#[test]
fn a_closed_connection_takes_its_records_with_it() {
    let store = store();
    let mine = envelope("mine", Some("key-1"), json!({ "tab": 1 }));
    serve(
        &store,
        &mine,
        1,
        &success(&mine, json!({ "moved": true })),
        NOW,
    );
    let theirs = envelope("theirs", Some("key-1"), json!({ "tab": 1 }));
    serve(
        &store,
        &theirs,
        2,
        &success(&theirs, json!({ "moved": true })),
        NOW,
    );
    assert_eq!(store.len(), 2);

    store.forget_principal(&principal(1));

    assert_eq!(
        store.len(),
        1,
        "only the gone connection's record is dropped"
    );
    let retry = envelope("retry", Some("key-1"), json!({ "tab": 1 }));
    assert!(
        serve(&store, &retry, 2, &success(&retry, json!({})), NOW).is_some(),
        "the connection that is still running keeps its guarantee"
    );
}

/// The window closed with the application still silent *and* the request
/// past every pre-dispatch refusal, so nobody can say whether the action
/// happened. The retry gets that answer, not a second execution and not an
/// indefinite hold.
#[test]
fn a_call_whose_outcome_is_unknown_refuses_its_retry_instead_of_repeating_it() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let mut ticket = ticket_for(&request, 1);
    assert!(IdempotencyStore::admit(&store, &mut ticket, &request, NOW).is_none());
    store.settle(&ticket, &request, None, true, NOW);
    drop(ticket);

    let retry = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    let answered = serve(&store, &retry, 1, &success(&retry, json!({})), NOW)
        .expect("the retry is answered from the store rather than dispatched");
    let ResponseOutcome::Failure { error } = answered.outcome else {
        panic!("an unknown outcome is a refusal");
    };
    assert_eq!(error.code.as_str(), codes::TIMEOUT);
    assert!(
        !error.retryable,
        "asking again under this key cannot resolve what asking again caused"
    );
    assert!(
        !error.context.next_steps.is_empty(),
        "the caller is told how to reconcile: by reading the state back"
    );
}

/// The same silence, but the request never got past the application's
/// pre-dispatch refusals, so it cannot have acted. Nothing is unknown
/// here, and a caller whose call never ran is owed its retry.
#[test]
fn a_call_that_never_reached_the_application_releases_its_key() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let mut ticket = ticket_for(&request, 1);
    assert!(IdempotencyStore::admit(&store, &mut ticket, &request, NOW).is_none());

    store.settle(&ticket, &request, None, false, NOW);
    drop(ticket);

    assert_eq!(store.len(), 0, "nothing happened, so nothing is recorded");
    let retry = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    assert!(
        serve(&store, &retry, 1, &success(&retry, json!({})), NOW).is_none(),
        "the retry reaches the application instead of a refusal it did not earn"
    );
}

/// A late answer is still the answer, and it is what the retry replays.
#[test]
fn a_late_answer_settles_the_key_with_what_actually_happened() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let mut ticket = ticket_for(&request, 1);
    assert!(IdempotencyStore::admit(&store, &mut ticket, &request, NOW).is_none());

    let late = success(&request, json!({ "moved": true }));
    store.settle(&ticket, &request, Some(&late), true, NOW);
    drop(ticket);

    let retry = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    let replayed = serve(&store, &retry, 1, &success(&retry, json!({})), NOW)
        .expect("the retry is answered from the store");
    assert_eq!(
        replayed.outcome,
        ResponseOutcome::Success {
            result: json!({ "moved": true })
        }
    );
}

#[test]
fn a_retryable_failure_is_never_recorded() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let backpressure = rebuild(
        &request,
        Vec::new(),
        ResponseOutcome::Failure {
            error: ControlError::new(
                ErrorCode::new(codes::BACKPRESSURE).expect("static error code is valid"),
                "application request queue is full",
                true,
            ),
        },
    );
    assert!(serve(&store, &request, 1, &backpressure, NOW).is_none());
    assert_eq!(store.len(), 0);

    let retry = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    assert!(
        serve(&store, &retry, 1, &success(&retry, json!({})), NOW).is_none(),
        "the retry the key was sent for still reaches the application"
    );
}

#[test]
fn a_non_retryable_failure_is_recorded_so_the_refusal_is_stable() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let refusal = rebuild(
        &request,
        Vec::new(),
        ResponseOutcome::Failure {
            error: ControlError::invalid_request("no such tab"),
        },
    );
    assert!(serve(&store, &request, 1, &refusal, NOW).is_none());
    assert_eq!(store.len(), 1);
}

#[test]
fn a_record_past_its_retention_window_re_executes() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    serve(
        &store,
        &request,
        1,
        &success(&request, json!({ "moved": true })),
        NOW,
    );

    let expired_at = NOW
        .checked_add(
            i64::try_from(CONTROL_IDEMPOTENCY_RETENTION_MS).expect("the window fits an i64"),
        )
        .expect("the test clock does not overflow");
    let retry = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    assert!(
        serve(&store, &retry, 1, &success(&retry, json!({})), expired_at).is_none(),
        "a key that aged out re-executes rather than replaying a stale answer"
    );
}

#[test]
fn a_clock_that_steps_backwards_does_not_flush_the_store() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    serve(
        &store,
        &request,
        1,
        &success(&request, json!({ "moved": true })),
        NOW,
    );

    let retry = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    let replayed = serve(&store, &retry, 1, &success(&retry, json!({})), NOW - 60_000)
        .expect("the record survives a clock that went backwards");
    assert!(matches!(replayed.outcome, ResponseOutcome::Success { .. }));
}

#[test]
fn the_store_evicts_the_oldest_rather_than_growing_past_its_cap() {
    let store = store();
    let oldest = envelope("oldest", Some("key-oldest"), json!({ "tab": 0 }));
    serve(
        &store,
        &oldest,
        1,
        &success(&oldest, json!({ "moved": true })),
        NOW,
    );
    // One more key than the cap holds: the first
    // `CONTROL_IDEMPOTENCY_MAX_ENTRIES` inserts fill it exactly and evict
    // nothing, so the eviction under test is the one the last insert forces.
    for index in 1..=CONTROL_IDEMPOTENCY_MAX_ENTRIES {
        let request = envelope(
            "filler",
            Some(&format!("key-{index}")),
            json!({ "tab": index }),
        );
        let now = NOW + index as i64;
        serve(&store, &request, 1, &success(&request, json!({})), now);
    }
    assert_eq!(store.len(), CONTROL_IDEMPOTENCY_MAX_ENTRIES);

    let retry = envelope("retry", Some("key-oldest"), json!({ "tab": 0 }));
    assert!(
        serve(&store, &retry, 1, &success(&retry, json!({})), NOW).is_none(),
        "the oldest key lost its guarantee to make room, as documented"
    );
}

#[test]
fn a_result_too_large_to_retain_keeps_a_non_retryable_tombstone() {
    let store = store();
    let request = envelope("first", Some("key-1"), json!({ "tab": 1 }));
    let oversized = success(
        &request,
        json!({ "blob": "x".repeat(CONTROL_IDEMPOTENCY_RECORD_MAX_BYTES + 1) }),
    );
    assert!(serve(&store, &request, 1, &oversized, NOW).is_none());
    assert_eq!(store.len(), 1);

    let retry = envelope("second", Some("key-1"), json!({ "tab": 1 }));
    let replay = serve(&store, &retry, 1, &success(&retry, json!({})), NOW)
        .expect("a retry cannot re-execute a mutation whose large result was lost");
    let ResponseOutcome::Failure { error } = replay.outcome else {
        panic!("the result is unknown")
    };
    assert_eq!(error.code.as_str(), codes::PAYLOAD_TOO_LARGE);
    assert!(!error.retryable);
    assert_eq!(error.context.details.unwrap()["outcome"], "unknown");
    assert!(!error.context.next_steps.is_empty());
}
