//! The event capabilities: `events.read` and `events.wait`.
//!
//! `events.read` is an ordinary UI-thread read of the journal, bounded like
//! every other capture. `events.wait` is the one tool built for patience: it
//! parks on the gateway side — holding a parked-waiter slot, never a UI
//! request slot — until the journal moves past its position or its timeout
//! elapses, and only then enters the UI queue for the bounded read that
//! completes the call (plan §6.4, contract §10).

use quantick_control::{
    cursor::{EventCursor, EventStart, resolve_event_read},
    error::ControlError,
    id::InstanceId,
    limits::{CONTROL_DEFAULT_PAGE_ITEMS, CONTROL_MAX_RESPONSE_BYTES, CONTROL_WAIT_TIMEOUT_MAX_MS},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::journal::{EventJournal, EventPage};

pub const READ_CAPABILITY_ID: &str = "events.read";
pub const WAIT_CAPABILITY_ID: &str = "events.wait";
pub const EVENTS_MODULE_ID: &str = "events";
pub const EVENTS_PERMISSION_ID: &str = "observe.events";

/// Keep one page well inside the response limit even when every event is at
/// its own maximum size.
const PAGE_BYTE_BUDGET: usize = CONTROL_MAX_RESPONSE_BYTES / 4;

/// `events.read`: a cursor from a previous page, or an explicit start.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventsReadInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<EventCursor>,
    /// Required on a first read (there is no implicit start position);
    /// forbidden together with a cursor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<EventStart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = CONTROL_DEFAULT_PAGE_ITEMS))]
    pub limit: Option<usize>,
}

/// `events.wait`: the same position, plus how long to wait for it to move.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventsWaitInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<EventCursor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<EventStart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = CONTROL_DEFAULT_PAGE_ITEMS))]
    pub limit: Option<usize>,
    #[schemars(range(min = 1, max = CONTROL_WAIT_TIMEOUT_MAX_MS), extend("x-unit" = "milliseconds"))]
    pub timeout_ms: u64,
}

/// A resolved read: where to start and what the resolution had to say about
/// retention. Produced on the UI thread from the journal's own bounds, or on
/// the gateway side from the journal's published bounds.
pub fn read_page(
    journal: &EventJournal,
    instance_id: &InstanceId,
    cursor: Option<&EventCursor>,
    start: Option<EventStart>,
    limit: Option<usize>,
    timed_out: bool,
) -> Result<EventPage, ControlError> {
    let position = resolve_event_read(instance_id, cursor, start, journal.bounds())?;
    let limit = limit
        .unwrap_or(CONTROL_DEFAULT_PAGE_ITEMS)
        .clamp(1, CONTROL_DEFAULT_PAGE_ITEMS);
    let slice = journal.read(position.next_sequence.get(), limit, PAGE_BYTE_BUDGET);
    Ok(EventPage {
        instance_id: instance_id.clone(),
        events: slice.events,
        next_cursor: EventCursor {
            instance_id: instance_id.clone(),
            next_sequence: quantick_control::wire::WireU64::new(slice.next_sequence),
        },
        dropped_before: position.dropped_before,
        has_more: slice.has_more,
        timed_out,
    })
}

/// Finish the page a `wait_for_change` returns. A retention gap the gateway
/// saw while resolving the wait is reported even though the read itself
/// started at the clamped position, and `timed_out` is honest: a change that
/// landed between the deadline and the read is a change, not a timeout.
pub fn complete_wait_page(mut page: EventPage, dropped_before: Option<EventCursor>) -> EventPage {
    if page.dropped_before.is_none() {
        page.dropped_before = dropped_before;
    }
    if page.timed_out && !page.events.is_empty() {
        page.timed_out = false;
    }
    page
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod events_tests;
