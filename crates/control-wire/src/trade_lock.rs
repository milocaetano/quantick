//! Wire identifiers and readbacks for the trading lock family.
//!
//! Owns the capability identifiers for `trade.lock.*` and
//! `session.lock_mark.set`, their journal event kinds, and their readback
//! rows.

use quantick_control::registry::IdempotencyPolicy;

use crate::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, TRADE_UNREACHABLE_TEST, journal};

pub const READ_CAPABILITY_ID: &str = "trade.lock.read";
pub const SET_CAPABILITY_ID: &str = "trade.lock.set";
pub const RESTORE_CAPABILITY_ID: &str = "trade.lock.restore_last_good";
pub const LOCK_NOW_CAPABILITY_ID: &str = "trade.lock.lock_now";
pub const MARK_READ_CAPABILITY_ID: &str = "trade.lock.mark.read";
pub const MARK_SET_CAPABILITY_ID: &str = "session.lock_mark.set";
/// What an edit journals under, with the caller's input as `asked`.
pub const CHANGED_EVENT_KIND: &str = "trade.lock.changed";
/// What a restore journals, with the caller's input as `asked`.
pub const RESTORED_EVENT_KIND: &str = "trade.lock.restored";
/// What a lock now journals, with the caller's input as `asked`.
pub const LOCKED_EVENT_KIND: &str = "trade.lock.locked";
/// What a mark display set journals.
pub const MARK_EVENT_KIND: &str = "session.lock_mark.changed";

/// How a client reconciles an interrupted set.
pub const READBACKS: &[Readback] = &[
    journal(
        SET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        CHANGED_EVENT_KIND,
        "payload.asked",
        "an event after the pre-call cursor carries the caller's input as `asked`",
        &[TRADE_UNREACHABLE_TEST],
    ),
    journal(
        RESTORE_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        RESTORED_EVENT_KIND,
        "payload.asked",
        "an event after the pre-call cursor carries the caller's input as `asked`",
        &[TRADE_UNREACHABLE_TEST],
    ),
    journal(
        LOCK_NOW_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        LOCKED_EVENT_KIND,
        "payload.asked",
        "an event after the pre-call cursor carries the caller's input as `asked`",
        &[TRADE_UNREACHABLE_TEST],
    ),
    journal(
        MARK_SET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        MARK_EVENT_KIND,
        "payload.display.lock_dashed, payload.display.break_even, payload.display.break_even_dashed",
        "an event after the pre-call cursor carries the display asked for",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays(1, Expect::Moves, r#"{"break_even": true}"#),
];
