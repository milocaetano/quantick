use quantick_control::{
    error::codes,
    id::{EventKind, ModuleId},
    wire::WireU64,
};
use serde_json::json;

use super::*;
use crate::journal::NewEvent;

fn instance() -> InstanceId {
    InstanceId::from_bytes([5; 16])
}

fn record(journal: &mut EventJournal, index: u64) {
    journal.record(
        NewEvent {
            module_id: ModuleId::new("test").unwrap(),
            kind: EventKind::new("test.n").unwrap(),
            actor: None,
            payload: json!({ "index": index }),
        },
        0,
    );
}

#[test]
fn a_first_read_needs_an_explicit_start_and_pages_from_there() {
    let (mut journal, _ticks) = EventJournal::with_bounds(16, 1 << 20);
    for index in 0..5 {
        record(&mut journal, index);
    }
    let neither = read_page(&journal, &instance(), None, None, None, false).unwrap_err();
    assert_eq!(neither.code.as_str(), codes::CURSOR_INVALID);

    let latest = read_page(
        &journal,
        &instance(),
        None,
        Some(EventStart::Latest),
        None,
        false,
    )
    .unwrap();
    assert!(latest.events.is_empty());
    assert_eq!(latest.next_cursor.next_sequence.get(), 6);

    let oldest = read_page(
        &journal,
        &instance(),
        None,
        Some(EventStart::Oldest),
        Some(2),
        false,
    )
    .unwrap();
    assert_eq!(oldest.events.len(), 2);
    assert!(oldest.has_more);
    assert_eq!(oldest.next_cursor.next_sequence.get(), 3);
    let rest = read_page(
        &journal,
        &instance(),
        Some(&oldest.next_cursor),
        None,
        None,
        false,
    )
    .unwrap();
    assert_eq!(rest.events.len(), 3);
    assert!(!rest.has_more);
    assert!(rest.dropped_before.is_none());
}

#[test]
fn an_expired_cursor_reports_dropped_before_and_a_foreign_cursor_is_invalid() {
    let (mut journal, _ticks) = EventJournal::with_bounds(3, 1 << 20);
    for index in 0..6 {
        record(&mut journal, index);
    }
    let expired = EventCursor {
        instance_id: instance(),
        next_sequence: WireU64::new(1),
    };
    let page = read_page(&journal, &instance(), Some(&expired), None, None, false).unwrap();
    assert_eq!(page.dropped_before.as_ref().unwrap().next_sequence.get(), 4);
    assert_eq!(page.events[0].sequence.get(), 4);

    let foreign = EventCursor {
        instance_id: InstanceId::from_bytes([9; 16]),
        next_sequence: WireU64::new(4),
    };
    let error = read_page(&journal, &instance(), Some(&foreign), None, None, false).unwrap_err();
    assert_eq!(error.code.as_str(), codes::CURSOR_INVALID);
}

#[test]
fn a_wait_page_keeps_the_gap_the_gateway_saw_and_is_no_timeout_once_events_landed() {
    let (mut journal, _ticks) = EventJournal::with_bounds(4, 1 << 20);
    for index in 0..8 {
        record(&mut journal, index);
    }
    let bounds = journal.bounds();
    // The gateway resolved a cursor from behind retention to the oldest
    // retained event before parking; the read starts there and, alone,
    // sees no gap.
    let evicted = EventCursor {
        instance_id: instance(),
        next_sequence: bounds.oldest_sequence,
    };
    let page = read_page(&journal, &instance(), Some(&evicted), None, None, true).unwrap();
    assert!(page.dropped_before.is_none());
    assert!(page.timed_out);
    let completed = complete_wait_page(page, Some(evicted.clone()));
    assert_eq!(completed.dropped_before, Some(evicted));
    assert!(
        !completed.timed_out,
        "events that landed between the deadline and the read are a change"
    );
    // An empty page past the deadline stays a timeout.
    let latest = EventCursor {
        instance_id: instance(),
        next_sequence: bounds.next_sequence,
    };
    let empty = read_page(&journal, &instance(), Some(&latest), None, None, true).unwrap();
    assert!(complete_wait_page(empty, None).timed_out);
}
