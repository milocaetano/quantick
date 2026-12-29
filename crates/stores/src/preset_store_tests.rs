use super::*;

#[test]
fn names_are_trimmed_bounded_in_characters_and_never_evict() {
    let mut store: Presets<i32> = Presets::default();
    let accented = "\u{e9}".repeat(MAX_NAME_LEN);
    for (name, taken) in [
        ("   ", false),
        (&*"x".repeat(MAX_NAME_LEN + 1), false),
        (&*accented, true),
        ("  spaced  ", true),
    ] {
        assert_eq!(store.insert(name, 0), taken, "{name:?}");
    }
    assert_eq!(
        store.names().collect::<Vec<_>>(),
        ["spaced", accented.as_str()]
    );

    for index in 0..MAX_PRESETS {
        store.insert(&format!("p{index:02}"), 1);
    }
    assert!(store.is_full());
    assert!(!store.insert("one more", 2), "no eviction");
    assert!(store.insert("p00", 2), "overwriting still works when full");
    assert_eq!(store.get("p00"), Some(&2));
    assert!(store.names().is_sorted());
    assert!(store.remove("p00"));
    assert!(!store.remove("p00"));
    assert!(!store.is_full());
}

/// A file may hold what a new save would refuse, and nothing of it is lost.
#[test]
fn a_file_is_listed_as_it_is_and_its_first_twin_answers() {
    let mut store: Presets<usize> = Presets::default();
    store.keep((), "p00".to_owned(), 91);
    store.keep((), " padded ".to_owned(), 90);
    for index in 0..MAX_PRESETS {
        store.keep((), format!("p{index:02}"), index);
    }
    assert_eq!(store.names().count(), MAX_PRESETS + 2);
    assert_eq!(store.get(" padded "), Some(&90));
    assert_eq!(store.get("p00"), Some(&91), "the first in the file");
    assert!(store.insert("p00", 92));
    assert_eq!(
        store.rows().filter(|(_, name, _)| *name == "p00").count(),
        2,
        "the hidden twin stays in the file"
    );
    assert!(store.remove("p00"));
    assert_eq!(store.get("p00"), None, "both go together");
}
