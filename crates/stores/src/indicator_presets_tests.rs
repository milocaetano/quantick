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
fn each_kind_has_a_list_of_its_own() {
    let mut store = PresetStore::default();
    for i in 0..crate::preset_store::MAX_PRESETS {
        assert!(store.insert(&copilot(), &format!("p{i}"), choppy()));
    }
    assert!(!store.insert(&copilot(), "one more", choppy()), "full");
    let ema = SavedKind::native("native.ema");
    assert!(!store.insert(&ema, "   ", choppy()), "blank name");
    assert!(store.insert(&ema, "p0", vec![SavedInput::Int(9)]));
    assert!(store.remove(&copilot(), "p0"));
    assert!(!store.remove(&copilot(), "p0"));
    assert_eq!(store.get(&ema, "p0"), Some(&[SavedInput::Int(9)][..]));
}

#[test]
fn an_over_full_file_is_kept_whole_and_takes_no_new_name() {
    let path = default_path();
    let count = crate::preset_store::MAX_PRESETS + 2;
    let rows: String = (0..count)
        .map(|index| {
            format!("[[presets]]\nname = \"p{index:02}\"\nkind = \"native_ema\"\ninputs = []\n")
        })
        .collect();
    std::fs::write(&path, format!("version = 1\n{rows}")).unwrap();
    let ema = SavedKind::native("native.ema");
    let mut store = PresetStore::load(&path);
    assert_eq!(store.names_for(&ema).count(), count);
    assert!(!store.insert(&ema, "one more", choppy()));
    assert!(store.insert(&ema, "p25", choppy()), "overwriting works");
}
