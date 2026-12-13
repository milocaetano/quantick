use super::*;

/// The whole policy, stated as a table, because the arms this crate can
/// reach and the arms an application happens to register are not the same
/// set: no capability in the desktop application declares `Required`
/// today, so without this the two `Required` rows would be exercised only
/// through the reference host's registry and never asserted as
/// themselves.
#[test]
fn check_idempotency_key_states_the_whole_policy() {
    // (policy, carries_key, dry_run) -> the refusal, or none.
    let cases = [
        (IdempotencyPolicy::Forbidden, false, false, None),
        (IdempotencyPolicy::Forbidden, false, true, None),
        (
            IdempotencyPolicy::Forbidden,
            true,
            false,
            Some("capability forbids idempotency keys"),
        ),
        (
            IdempotencyPolicy::Forbidden,
            true,
            true,
            Some("capability forbids idempotency keys"),
        ),
        (IdempotencyPolicy::Optional, false, false, None),
        (IdempotencyPolicy::Optional, true, false, None),
        (IdempotencyPolicy::Optional, true, true, None),
        (
            IdempotencyPolicy::Required,
            false,
            false,
            Some("capability requires an idempotency key"),
        ),
        // A dry run changes nothing, so there is nothing for a key to
        // deduplicate and none is demanded. This is the row that has no
        // caller anywhere in the tree today.
        (IdempotencyPolicy::Required, false, true, None),
        (IdempotencyPolicy::Required, true, false, None),
        (IdempotencyPolicy::Required, true, true, None),
    ];

    for (policy, carries_key, dry_run, expected) in cases {
        let outcome = check_idempotency_key(policy, carries_key, dry_run);
        match (expected, outcome) {
            (None, Ok(())) => {}
            (Some(message), Err(error)) => {
                assert_eq!(
                    error.message, message,
                    "{policy:?}, key={carries_key}, dry_run={dry_run}"
                );
                assert!(
                    !error.retryable,
                    "{policy:?}: a policy refusal does not change on a retry"
                );
            }
            (expected, outcome) => panic!(
                "{policy:?}, key={carries_key}, dry_run={dry_run}: \
                     expected {expected:?}, got {outcome:?}"
            ),
        }
    }
}
