//! Wire identifiers and readbacks of `plugin.notice.*`: the strip at the top of a
//! chart, and the answer to its question.

use quantick_control::registry::IdempotencyPolicy;

use crate::readback::{Readback, TRADE_UNREACHABLE_TEST, journal};

pub const READ_CAPABILITY_ID: &str = "plugin.notice.read";
pub const ANSWER_CAPABILITY_ID: &str = "plugin.notice.answer";
/// What an answer journals under, with the caller's input as `asked`.
pub const ANSWERED_EVENT_KIND: &str = "plugin.notice.answered";

/// How a client reconciles an interrupted answer.
pub const READBACKS: &[Readback] = &[journal(
    ANSWER_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    ANSWERED_EVENT_KIND,
    "payload.asked",
    "an event after the pre-call cursor carries the caller's input as `asked`",
    &[TRADE_UNREACHABLE_TEST],
)];
