use super::*;
fn input(operation: PickerAction, offset: usize, limit: usize) -> PickerInput {
    PickerInput {
        operation,
        offset,
        limit,
    }
}
fn search(query: String, category: &str) -> PickerAction {
    PickerAction::Search {
        query,
        category: category.into(),
    }
}
#[test]
fn requests_are_refused_whole_before_the_owner() {
    for (row, operation, limit, error) in [
        ("limit 0", PickerAction::Close, 0, "limit must be in 1..=64"),
        (
            "limit 65",
            PickerAction::Inspect,
            65,
            "limit must be in 1..=64",
        ),
        (
            "long query",
            search("a".repeat(257), "native"),
            64,
            "query exceeds 256 bytes",
        ),
        (
            "bad category",
            search("ema".into(), "community"),
            64,
            "unknown indicator category",
        ),
    ] {
        assert_eq!(
            request(&input(operation, 0, limit))
                .err()
                .map(|refusal| refusal.to_string())
                .as_deref(),
            Some(error),
            "{row}"
        );
    }
    assert_eq!(
        request(&input(search("a".repeat(256), "scripts"), 0, 64)),
        Ok(Request::Search {
            query: "a".repeat(256),
            category: Category::Scripts
        })
    );
}
#[test]
fn pages_are_bounded_and_entries_keep_their_wire_identity() {
    let mut picker = Picker::default();
    picker.apply((9, 0), Request::Open);
    let entries = vec![
        Entry {
            choice: Choice::Native("native.cvd"),
            name: "CVD".into(),
            category: Category::Native,
        },
        Entry {
            choice: Choice::Script(3),
            name: "x".repeat(600),
            category: Category::Scripts,
        },
    ];
    let page = result(
        &picker,
        entries.clone(),
        &input(PickerAction::Inspect, 0, 1),
    );
    assert_eq!(page.entries[0].id, "native.cvd");
    assert_eq!((page.total, page.next_offset), (2, Some(1)));
    let last = result(&picker, entries, &input(PickerAction::Inspect, 1, 64));
    assert_eq!(last.entries[0].id, "script.3");
    assert_eq!(last.entries[0].name.len(), 512);
    assert_eq!(last.next_offset, None);
}
