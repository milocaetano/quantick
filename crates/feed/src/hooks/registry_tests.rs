use super::*;

#[test]
fn readable_owners_preserve_complete_cells_notes_modes_and_missing_owners() {
    static A: HookSpec = HookSpec::new("QUANTICK_ALPHA");
    static B: HookSpec = HookSpec::new("QUANTICK_BETA");
    let hooks = [
        ("crates/ui-egui/src/first_owner.rs", &A),
        ("crates/ui-egui/src/second_owner.rs", &B),
    ];
    let prose = "Intro\n| Hook | Reaches |\n| --- | --- |\n\
            | `QUANTICK_ALPHA=one` | Complete \\| escaped pipe, `code`, and Unicode — kept. |\n\
            Notes stay between these rows.\n\
            | `QUANTICK_BETA` / `QUANTICK_ALPHA=two` | Both owners, in this order. |\n\
            | `QUANTICK_MISSING` | Missing stays missing. |\n";
    let rendered = render_registry(&hooks, prose);
    assert!(rendered.contains("| owner | `first_owner.rs` |"));
    assert!(rendered.contains(
        "| `QUANTICK_ALPHA=one` | owner | Complete \\| escaped pipe, `code`, and Unicode — kept. |"
    ));
    assert!(rendered.contains("| `QUANTICK_BETA` / `QUANTICK_ALPHA=two` | `second_owner.rs`, owner | Both owners, in this order. |"));
    assert!(rendered.contains("| `QUANTICK_MISSING` | — | Missing stays missing. |"));
    let first = rendered.find("`QUANTICK_ALPHA=one`").unwrap();
    let note = rendered.find("Notes stay between these rows.").unwrap();
    let second = rendered.find("`QUANTICK_BETA` / ").unwrap();
    assert!(first < note && note < second);
    assert_eq!(rendered.matches("`QUANTICK_ALPHA=one`").count(), 1);
    assert_eq!(rendered.matches("`QUANTICK_ALPHA=two`").count(), 1);
}

#[test]
fn owner_keys_are_deterministic_and_avoid_singleton_and_basename_collisions() {
    static A: HookSpec = HookSpec::new("QUANTICK_ALPHA");
    static B: HookSpec = HookSpec::new("QUANTICK_BETA");
    static C: HookSpec = HookSpec::new("QUANTICK_GAMMA");
    let hooks = [
        ("crates/ui-egui/src/a/shared_owner.rs", &A),
        ("crates/ui-egui/src/b/shared_owner.rs", &B),
        ("crates/ui-egui/src/c/shared_owner.rs", &C),
    ];
    let prose = "| Hook | Reaches |\n| --- | --- |\n\
            | `QUANTICK_ALPHA=one` | A one. |\n\
            | `QUANTICK_ALPHA=two` | A two. |\n\
            | `QUANTICK_BETA` | B singleton. |\n\
            | `QUANTICK_GAMMA=one` | C one. |\n\
            | `QUANTICK_GAMMA=two` | C two. |\n";
    let rendered = render_registry(&hooks, prose);
    assert_eq!(
        rendered,
        render_registry(&[hooks[2], hooks[0], hooks[1]], prose)
    );
    assert!(rendered.contains("| owner | `a/shared_owner.rs` |"));
    assert!(rendered.contains("| c/shared_owner | `c/shared_owner.rs` |"));
    assert!(rendered.contains("| `QUANTICK_BETA` | `b/shared_owner.rs` | B singleton. |"));
    assert!(
        !rendered.contains("| shared_owner |"),
        "the singleton reserves this readable key"
    );
}

#[test]
fn owner_key_candidates_normalize_modules_and_keep_exact_fallback() {
    assert_eq!(
        owner_key_candidates("surfaces/drawing_chrome/mod.rs"),
        [
            "chrome",
            "drawing_chrome",
            "surfaces/drawing_chrome",
            "surfaces/drawing_chrome/mod.rs"
        ]
    );
    assert_eq!(
        owner_key_candidates("crates/feed/src/lib.rs"),
        ["feed", "crates/feed", "crates/feed/src/lib.rs"]
    );
    assert_eq!(owner_key_candidates("plain.rs"), ["plain", "plain.rs"]);
}

#[test]
fn singleton_or_missing_owners_need_no_legend() {
    static A: HookSpec = HookSpec::new("QUANTICK_ALPHA");
    let rendered = render_registry(
        &[("crates/ui-egui/src/one.rs", &A)],
        "| Hook | Reaches |\n| --- | --- |\n| `QUANTICK_ALPHA` | One. |\n| `QUANTICK_MISSING` | None. |\n",
    );
    assert!(!rendered.contains("Owner keys"));
    assert!(rendered.contains("| `QUANTICK_ALPHA` | `one.rs` | One. |"));
    assert!(rendered.contains("| `QUANTICK_MISSING` | — | None. |"));
}

#[test]
fn an_exact_path_remains_available_when_every_short_key_is_taken() {
    let owners = std::collections::BTreeMap::from([
        ("QUANTICK_ALPHA", "a/foo.rs"),
        ("QUANTICK_BETA", "foo.rs"),
    ]);
    let body = "| `QUANTICK_ALPHA=one` | A. |\n| `QUANTICK_ALPHA=two` | A. |\n\
            | `QUANTICK_BETA=one` | B. |\n| `QUANTICK_BETA=two` | B. |\n";
    let keys = owner_keys(&owners, body);
    assert_eq!(keys["a/foo.rs"], "foo");
    assert_eq!(keys["foo.rs"], "foo.rs");
}

#[test]
fn keys_reconstruct_each_distinct_owner_in_original_row_order() {
    let owners = std::collections::BTreeMap::from([
        ("QUANTICK_ALPHA", "a/owner.rs"),
        ("QUANTICK_BETA", "b/owner.rs"),
    ]);
    let body = "| `QUANTICK_BETA` / `QUANTICK_ALPHA` | Both. |\n\
            | `QUANTICK_ALPHA` / `QUANTICK_BETA` | Reverse. |\n";
    let keys = owner_keys(&owners, body);
    let reverse: std::collections::BTreeMap<_, _> = keys
        .iter()
        .map(|(path, key)| (key.as_str(), *path))
        .collect();
    assert_eq!(reverse.len(), keys.len(), "no two paths share a key");
    for (line, expected) in body.lines().zip([
        vec!["b/owner.rs", "a/owner.rs"],
        vec!["a/owner.rs", "b/owner.rs"],
    ]) {
        let rendered = fuse_row(line, &owners, &keys).unwrap();
        let owner_cell = rendered.split(" | ").nth(1).unwrap();
        let reconstructed: Vec<_> = owner_cell.split(", ").map(|key| reverse[key]).collect();
        assert_eq!(reconstructed, expected);
    }
}
