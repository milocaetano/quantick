//! The refusal a client gets when the gateway cannot put an answer on the
//! wire: what it says about whether the call acted.

use quantick_control::codec::CodecError;
use quantick_control::error::codes;

use super::unencodable;

/// A v1 answer the wire refuses (a float `fraction`) came from a call that
/// may have acted: the refusal says to read the state back, points at a newer
/// version, and is not retryable, so a keyed retry replays it instead of
/// acting twice. An answer too large to send says the same about acting but
/// names no newer version, since a version does not shrink it.
#[test]
fn an_unencodable_answer_says_the_call_may_have_acted() {
    for (error, code, names_a_newer_version) in [
        (
            CodecError::FloatingPointNumber,
            codes::CAPABILITY_UNAVAILABLE,
            true,
        ),
        (
            CodecError::PayloadTooLarge {
                declared: 2,
                limit: 1,
            },
            codes::PAYLOAD_TOO_LARGE,
            false,
        ),
    ] {
        let refusal = unencodable(&error);
        let steps = &refusal.context.next_steps;
        assert_eq!(refusal.code.as_str(), code, "{error}");
        assert!(!refusal.retryable, "{error}");
        assert!(
            steps
                .iter()
                .any(|step| step.contains("read the state back")),
            "{error}: {steps:?}"
        );
        assert_eq!(
            steps.iter().any(|step| step.contains("control.describe")),
            names_a_newer_version,
            "{error}: {steps:?}"
        );
    }
}
