use super::*;
use std::path::PathBuf;

/// A per-thread scratch file for `name`, shared with `symbols_file_tests`.
pub(super) fn scratch(name: &str) -> PathBuf {
    crate::scratch::thread_dir("symbols").join(format!("{name}.toml"))
}

#[test]
fn adding_is_idempotent_and_ordered_by_when_it_happened() {
    let mut added = AddedSymbols::default();
    assert!(added.add("mt", "WINQ26"));
    assert!(added.add("mt", "WDOZ25"));
    assert!(
        !added.add("mt", "WINQ26"),
        "the same symbol twice records once"
    );
    assert_eq!(added.for_feed("mt"), ["WINQ26", "WDOZ25"]);
    assert!(added.contains("mt", "WDOZ25"));
    assert!(!added.contains("mt", "NOPE"));
    assert!(added.for_feed("other").is_empty());
}

#[test]
fn removing_forgets_the_symbol_and_the_feed_when_it_empties() {
    let mut added = AddedSymbols::default();
    added.add("mt", "WINQ26");
    added.add("mt", "WDOZ25");

    assert!(added.remove("mt", "WINQ26"));
    assert_eq!(added.for_feed("mt"), ["WDOZ25"]);
    assert!(!added.remove("mt", "WINQ26"), "gone stays gone");

    assert!(added.remove("mt", "WDOZ25"));
    assert!(
        added.entries().next().is_none(),
        "a feed with nothing added leaves no entry behind"
    );
}

#[test]
fn a_round_trip_keeps_every_addition_and_the_file_explains_itself() {
    let path = scratch("round-trip");
    let _ = std::fs::remove_file(&path);
    let mut added = AddedSymbols::default();
    added.add("metatrader-b3", "WINQ26");
    added.add("binance", "SOLUSDT");

    save(&path, &added).expect("the scratch file is writable");

    let text = std::fs::read_to_string(&path).expect("the file was written");
    assert!(
        text.starts_with("# quantick"),
        "the file says what it is: {text}"
    );
    assert!(
        text.contains("Deleting this file"),
        "and that it is safe to delete: {text}"
    );
    assert_eq!(load(&path), {
        let mut expected = added.clone();
        expected.version = FORMAT_VERSION;
        expected
    });
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_missing_or_unusable_file_starts_empty_and_is_kept() {
    let missing = scratch("missing");
    let _ = std::fs::remove_file(&missing);
    assert_eq!(load(&missing), AddedSymbols::default());

    crate::versioned_store::fixture::assert_kept_through_a_save(
        &scratch("broken"),
        |path| assert_eq!(load(path), AddedSymbols::default()),
        |path| save(path, &AddedSymbols::default()).unwrap(),
    );
}
