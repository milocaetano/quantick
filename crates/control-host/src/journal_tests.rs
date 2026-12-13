use super::*;

fn event(kind: &str, payload: Value) -> NewEvent {
    NewEvent {
        module_id: ModuleId::new("test").unwrap(),
        kind: EventKind::new(kind).unwrap(),
        actor: None,
        payload,
    }
}

#[test]
fn sequences_are_monotonic_and_the_signal_follows_the_journal() {
    let (mut journal, ticks) = EventJournal::with_bounds(8, 1 << 20);
    let signal = journal.signal();
    assert_eq!(signal.next_sequence(), 1);
    let first = journal.record(event("test.one", json!({})), 1);
    let second = journal.record(event("test.two", json!({})), 2);
    assert_eq!(first.get(), 1);
    assert_eq!(second.get(), 2);
    assert_eq!(signal.next_sequence(), 3);
    assert_eq!(signal.oldest_sequence(), 1);
    // One tick is enough: the channel holds one and the second record
    // found it already pending, which is what "look again" means.
    assert!(ticks.try_recv().is_ok());
    assert!(ticks.try_recv().is_err());
}

#[test]
fn capacity_evicts_the_oldest_and_a_read_below_the_window_starts_at_the_oldest() {
    let (mut journal, _ticks) = EventJournal::with_bounds(3, 1 << 20);
    for index in 0..5 {
        journal.record(event("test.n", json!({ "index": index })), i64::from(index));
    }
    assert_eq!(journal.len(), 3);
    assert_eq!(journal.bounds().oldest_sequence.get(), 3);
    assert_eq!(journal.bounds().next_sequence.get(), 6);
    let slice = journal.read(1, 10, 1 << 20);
    assert_eq!(
        slice
            .events
            .iter()
            .map(|event| event.sequence.get())
            .collect::<Vec<_>>(),
        vec![3, 4, 5]
    );
    assert_eq!(slice.next_sequence, 6);
    assert!(!slice.has_more);
}

#[test]
fn byte_budget_evicts_too_and_an_oversized_payload_keeps_a_summary() {
    let (mut journal, _ticks) = EventJournal::with_bounds(100, 600);
    for index in 0..10 {
        journal.record(
            event("test.n", json!({ "pad": "x".repeat(100), "index": index })),
            0,
        );
    }
    assert!(
        journal.len() < 10,
        "the byte budget evicts before capacity does"
    );
    assert!(journal.len() >= 1);

    let (mut journal, _ticks) = EventJournal::with_bounds(4, 1 << 30);
    let huge = "y".repeat(CONTROL_EVENT_MAX_BYTES + 1);
    journal.record(event("test.big", json!({ "blob": huge })), 0);
    let slice = journal.read(1, 1, 1 << 30);
    assert_eq!(
        slice.events[0].payload["unavailable"],
        OVERSIZED_PAYLOAD_MARKER
    );
    assert!(
        slice.events[0].payload["payload_bytes"].as_u64().unwrap() > CONTROL_EVENT_MAX_BYTES as u64
    );
}

#[test]
fn a_page_is_bounded_by_items_and_by_bytes_and_says_when_more_remain() {
    let (mut journal, _ticks) = EventJournal::with_bounds(100, 1 << 20);
    for index in 0..6 {
        journal.record(event("test.n", json!({ "index": index })), 0);
    }
    let page = journal.read(1, 2, 1 << 20);
    assert_eq!(page.events.len(), 2);
    assert_eq!(page.next_sequence, 3);
    assert!(page.has_more);
    let rest = journal.read(page.next_sequence, 10, 1 << 20);
    assert_eq!(rest.events.len(), 4);
    assert!(!rest.has_more);
    // A byte budget smaller than one event still returns that one event,
    // so a reader always makes progress.
    let tiny = journal.read(1, 10, 1);
    assert_eq!(tiny.events.len(), 1);
    assert!(tiny.has_more);
}
