use quantick_drawings::PresetHost;
use quantick_drawings::presets::PRESETS_FILE;
use quantick_stores::versioned_store;

quantick_test_support::scratch!();

/// Open over a file holding `text`, then save a preset through the store.
fn open_and_save(label: &str, text: &str) -> std::path::PathBuf {
    let path = thread_dir(label).join(PRESETS_FILE);
    std::fs::write(&path, text).unwrap();
    let mut store = super::open(path.clone());
    let value = toml::Value::Boolean(true);
    assert!(store.save_custom_preset("trend-line", "mine", value, false));
    path
}

#[test]
fn an_unreadable_file_is_set_aside_before_anything_is_saved() {
    let path = open_and_save("presets-unreadable", "not = [toml");
    let kept = versioned_store::records()
        .into_iter()
        .find(|record| record.path == path)
        .expect("the trader is told");
    let versioned_store::SetAsideKind::SetAside { renamed_to } = kept.kind else {
        panic!("set aside, not {:?}", kept.kind);
    };
    assert_eq!(std::fs::read_to_string(renamed_to).unwrap(), "not = [toml");
    assert!(std::fs::read_to_string(&path).unwrap().contains("mine"));
}

#[test]
fn a_newer_file_stays_in_place_and_is_never_overwritten() {
    let text = "version = 9\ntools = 'a shape this build does not know'\n";
    let path = open_and_save("presets-newer", text);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert!(
        versioned_store::notice(&path).is_some(),
        "the trader is told"
    );
}
