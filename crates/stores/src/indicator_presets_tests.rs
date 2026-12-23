use super::*;

/// A scratch store per test thread, as the window's own `cfg!(test)`
/// path used to give.
fn default_path() -> std::path::PathBuf {
    crate::scratch::thread_dir("indicator-presets").join(PRESETS_FILE)
}

fn copilot() -> SavedKind {
    SavedKind::Script {
        name: "copilot.pine".to_owned(),
    }
}

fn choppy() -> Vec<SavedInput> {
    vec![SavedInput::Int(120), SavedInput::Float(4.5)]
}

#[test]
fn presets_round_trip_through_disk() {
    let path = default_path();
    let mut store = PresetStore::default();
    assert!(store.insert(&copilot(), "choppy day", choppy()));
    assert!(store.insert(
        &SavedKind::native("native.ema"),
        "fast",
        vec![SavedInput::Int(9)]
    ));
    store.save(&path).unwrap();

    let loaded = PresetStore::load(&path);
    assert_eq!(
        loaded.names_for(&copilot()).collect::<Vec<_>>(),
        ["choppy day"],
        "a Copilot preset never offers itself to an EMA"
    );
    assert_eq!(loaded.get(&copilot(), "choppy day"), Some(&choppy()[..]));
    assert_eq!(
        loaded.get(&SavedKind::native("native.ema"), "fast"),
        Some(&[SavedInput::Int(9)][..])
    );
    std::fs::remove_file(&path).ok();
}

/// The presets a trader saved for their EMA are addressed by kind, and
/// before the native catalog that kind was spelled `native_ema` in the
/// file. Losing the mapping would not error — it would quietly show an
/// empty preset menu on an indicator that has presets, which is worse.
#[test]
fn presets_saved_before_the_catalog_still_belong_to_their_native() {
    let path = default_path();
    std::fs::write(
        &path,
        "version = 1

             [[presets]]
kind = \"native_ema\"
name = \"fast\"

             [[presets.inputs]]
type = \"int\"
value = 9

             [[presets]]
kind = \"native_cvd\"
name = \"plain\"
inputs = []
",
    )
    .unwrap();

    let loaded = PresetStore::load(&path);
    assert_eq!(
        loaded
            .names_for(&SavedKind::native("native.ema"))
            .collect::<Vec<_>>(),
        ["fast"],
        "the old spelling names the catalog's EMA"
    );
    assert_eq!(
        loaded.get(&SavedKind::native("native.ema"), "fast"),
        Some(&[SavedInput::Int(9)][..])
    );
    assert_eq!(
        loaded
            .names_for(&SavedKind::native("native.cvd"))
            .collect::<Vec<_>>(),
        ["plain"]
    );
    std::fs::remove_file(&path).ok();
}

/// The built-in EMA is now `ema.js`: presets saved on `ema.pine` load as
/// its own, and one it already has under the same name wins.
#[test]
fn presets_saved_on_a_retired_built_in_belong_to_its_twin() {
    let path = default_path();
    let script = |name: &str| SavedKind::Script {
        name: name.to_owned(),
    };
    let mut store = PresetStore::default();
    assert!(store.insert(&script("ema.pine"), "fast", vec![SavedInput::Int(9)]));
    assert!(store.insert(&script("ema.pine"), "slow", vec![SavedInput::Int(50)]));
    assert!(store.insert(&script("ema.js"), "slow", vec![SavedInput::Int(200)]));
    store.save(&path).unwrap();

    let loaded = PresetStore::load(&path);
    let twin = script("ema.js");
    assert_eq!(
        loaded.names_for(&twin).collect::<Vec<_>>(),
        ["fast", "slow"]
    );
    assert_eq!(loaded.get(&twin, "fast"), Some(&[SavedInput::Int(9)][..]));
    assert_eq!(
        loaded.get(&twin, "slow"),
        Some(&[SavedInput::Int(200)][..]),
        "the twin's own preset wins"
    );
    assert_eq!(loaded.names_for(&script("ema.pine")).count(), 0);
    std::fs::remove_file(&path).ok();
}

#[test]
fn a_missing_or_unusable_file_costs_no_chart_and_is_kept() {
    let count = |path: &Path| PresetStore::load(path).names_for(&copilot()).count();
    assert_eq!(count(&default_path()), 0);
    crate::versioned_store::fixture::assert_kept_through_a_save(
        &default_path(),
        |path| assert_eq!(count(path), 0),
        |path| PresetStore::default().save(path).unwrap(),
    );
}

#[test]
fn names_are_trimmed_and_bounded_and_the_store_refuses_to_evict() {
    let mut store = PresetStore::default();
    assert!(!store.insert(&copilot(), "   ", choppy()), "blank name");
    assert!(
        !store.insert(&copilot(), &"x".repeat(MAX_NAME_LEN + 1), choppy()),
        "a name too long to show"
    );
    assert!(store.insert(&copilot(), "  spaced  ", choppy()));
    assert_eq!(store.names_for(&copilot()).collect::<Vec<_>>(), ["spaced"]);

    for i in 0..MAX_PRESETS_PER_KIND {
        store.insert(&copilot(), &format!("p{i}"), choppy());
    }
    assert!(store.is_full(&copilot()));
    assert!(
        !store.insert(&copilot(), "one more", choppy()),
        "no eviction"
    );
    assert!(
        store.insert(&copilot(), "p0", vec![SavedInput::Int(1)]),
        "overwriting an existing name still works when full"
    );
    assert!(
        store.insert(
            &SavedKind::native("native.ema"),
            "ema",
            vec![SavedInput::Int(9)]
        ),
        "another kind's shelf is not full"
    );
    assert!(store.remove(&copilot(), "p0"));
    assert!(!store.remove(&copilot(), "p0"));
}
