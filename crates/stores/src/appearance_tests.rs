use super::*;
use crate::scratch::ScratchDir;
use quantick_appearance::{DARK, LIGHT};

#[test]
fn builtin_choice_preserves_authored_source_and_roundtrips_active_destination() {
    let scratch = ScratchDir::new("appearance-choice");
    let path = scratch.path().join("community.toml");
    let authored = "version=1\nname='Light'\n[colors]\naccent='#AABBCC'";
    std::fs::write(&path, authored).unwrap();
    let mut store = AppearanceStore::open(path.clone());
    assert_eq!(
        store.builtin(),
        None,
        "names never establish builtin identity"
    );
    store.apply_builtin(Builtin::Light, true).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), authored);
    let mut reopened = AppearanceStore::open(path.clone());
    assert_eq!(reopened.builtin(), Some(Builtin::Light));
    assert!(reopened.durable());
    reopened.apply_builtin(Builtin::Dark, true).unwrap();
    assert_eq!(
        AppearanceStore::open(path.clone()).builtin(),
        Some(Builtin::Dark)
    );
    let custom = format!("# authored copy\n{LIGHT}");
    reopened.apply_candidate(&custom, true).unwrap();
    let final_state = AppearanceStore::open(path.clone());
    assert_eq!(final_state.builtin(), None);
    assert_eq!(final_state.source(), Some(custom.as_str()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), authored);
}

#[test]
fn failed_builtin_save_preserves_source_destination_and_inspection() {
    let scratch = ScratchDir::new("appearance-choice-failure");
    let path = scratch.path().join(THEME_FILE);
    let mut store = AppearanceStore::open(path.clone());
    std::fs::create_dir(&store.choice_path).unwrap();
    assert!(store.apply_builtin(Builtin::Light, true).is_err());
    assert_eq!(store.builtin(), Some(Builtin::Dark));
    assert_eq!(store.inspection_revision(), 0);
    assert!(!store.durable());
    store.apply_candidate(LIGHT, true).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), LIGHT);
}

#[test]
fn builtin_session_choice_never_creates_saved_preference() {
    let scratch = ScratchDir::new("appearance-choice-session");
    let path = scratch.path().join(THEME_FILE);
    let mut store = AppearanceStore::open(path.clone());
    store.apply_builtin(Builtin::Light, false).unwrap();
    assert_eq!(store.builtin(), Some(Builtin::Light));
    assert!(!store.choice_path.exists());
    assert_eq!(AppearanceStore::open(path).builtin(), Some(Builtin::Dark));
}

#[test]
fn saves_off_refuses_builtin_preference_before_publication() {
    use quantick_workspace::write_refusal::{WritesRefused, refuse_writes_on_this_thread};
    let scratch = ScratchDir::new("appearance-choice-refused");
    let mut store = AppearanceStore::open(scratch.path().join(THEME_FILE));
    refuse_writes_on_this_thread(Some(WritesRefused {
        hooks: vec!["QUANTICK_UNKNOWN_TEST".into()],
    }));
    let result = store.apply_builtin(Builtin::Light, true);
    refuse_writes_on_this_thread(None);
    assert!(result.is_err());
    assert_eq!(store.builtin(), Some(Builtin::Dark));
    assert!(!store.choice_path.exists());
    assert_eq!(store.inspection_revision(), 0);
}

#[test]
fn utf8_byte_boundary_is_shared_by_load_session_and_durable_apply() {
    let scratch = ScratchDir::new("appearance-bounds");
    let path = scratch.path().join(THEME_FILE);
    let prefix = "version = 1\nname = 'Bounds'\n#";
    let mut exact = format!(
        "{prefix}{}",
        "\u{00e9}".repeat((MAX_SOURCE_BYTES - prefix.len()) / 2)
    );
    while exact.len() < MAX_SOURCE_BYTES {
        exact.push(' ');
    }
    let mut store = AppearanceStore::open(path.clone());
    store.apply_candidate(&exact, true).unwrap();
    assert_eq!(load(&path).unwrap().source(), Some(exact.as_str()));
    let over = format!("{exact}\u{00e9}");
    assert!(
        over.chars().count() < MAX_SOURCE_BYTES,
        "runtime also enforces UTF-8 bytes"
    );
    assert!(store.apply_candidate(&over, false).is_err());
    assert!(store.apply_candidate(&over, true).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), exact);
    std::fs::write(&path, &over).unwrap();
    assert!(load(&path).is_err());
}

#[test]
fn external_tmp_destination_never_aliases_or_overwrites_staging() {
    let scratch = ScratchDir::new("appearance-tmp");
    let path = scratch.path().join("community.tmp");
    std::fs::write(&path, DARK).unwrap();
    let mut store = AppearanceStore::open(path.clone());
    store.apply_candidate(LIGHT, true).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), LIGHT);
    let staging = scratch.path().join("community.tmp.quantick-appearance.tmp");
    assert!(!staging.exists());
    std::fs::write(&staging, "another writer").unwrap();
    assert!(store.apply_candidate(DARK, true).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), LIGHT);
    assert_eq!(std::fs::read_to_string(&staging).unwrap(), "another writer");
    assert_eq!(store.source(), Some(LIGHT));
}

#[test]
fn session_then_durable_same_source_writes_and_removed_destinations_are_repaired() {
    let scratch = ScratchDir::new("appearance-session-save");
    let path = scratch.path().join(THEME_FILE);
    let mut store = AppearanceStore::open(path.clone());
    store.apply_candidate(LIGHT, false).unwrap();
    let revision = store.revision();
    let inspection = store.inspection_revision();
    assert!(!path.exists());
    assert!(!store.durable());
    assert_eq!(store.origin(), "session");
    assert_eq!(
        store.apply_candidate(LIGHT, true).unwrap(),
        ApplyOutcome::Unchanged
    );
    assert!(store.durable());
    assert_eq!(store.inspection_revision(), inspection + 1);
    store.apply_candidate(LIGHT, true).unwrap();
    assert_eq!(store.inspection_revision(), inspection + 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), LIGHT);
    std::fs::remove_file(&path).unwrap();
    store.apply_candidate(LIGHT, true).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), LIGHT);
    let formatted = format!("# different formatting\n{LIGHT}");
    store.apply_candidate(&formatted, true).unwrap();
    assert_eq!(store.revision(), revision);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), formatted);
    let other = scratch.path().join("other.toml");
    let mut state = load(&path).unwrap();
    apply_and_save(&mut state, &other, &formatted).unwrap();
    assert_eq!(std::fs::read_to_string(other).unwrap(), formatted);
}

#[test]
fn failed_candidates_and_disabled_same_source_save_preserve_all_state() {
    use quantick_workspace::write_refusal::{WritesRefused, refuse_writes_on_this_thread};
    let scratch = ScratchDir::new("appearance-owner-atomicity");
    let path = scratch.path().join(THEME_FILE);
    std::fs::write(&path, "old invalid file").unwrap();
    let mut store = AppearanceStore::open(path.clone());
    assert!(store.load_failed());
    store.apply_candidate(LIGHT, false).unwrap();
    let revision = store.revision();
    for source in [
        "version = 99\nname = 'bad'",
        "version = 1\nname = 'bad'\n[colors]\ncanvas = 'invalid'",
        "version = 1\nname = 'bad'\n[typography.body]\nsize = -1",
        "version = 1\nname = 'bad'\ncandle_fill_opacity = 1.01",
        "version = 1\nname = 'bad'\n[orderflow.colors]\nbuy = '#ffffff80'",
    ] {
        assert!(store.apply_candidate(source, true).is_err());
        assert_eq!(store.source(), Some(LIGHT));
        assert_eq!(store.revision(), revision);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old invalid file");
    }
    assert!(
        store
            .apply_candidate(&" ".repeat(MAX_SOURCE_BYTES + 1), false)
            .is_err()
    );
    refuse_writes_on_this_thread(Some(WritesRefused {
        hooks: vec!["QUANTICK_UNKNOWN_TEST".into()],
    }));
    assert!(!store.writes_enabled());
    let result = store.apply_candidate(LIGHT, true);
    refuse_writes_on_this_thread(None);
    assert!(result.is_err());
    assert!(!store.durable());
    assert_eq!(store.origin(), "session");
    assert!(store.load_failed());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old invalid file");
    store.apply_candidate(LIGHT, true).unwrap();
    assert!(!store.load_failed());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), LIGHT);
}

#[test]
fn save_reload_keeps_the_same_resolved_theme_and_original_source() {
    let scratch = ScratchDir::new("appearance-roundtrip");
    let path = scratch.path().join(THEME_FILE);
    let mut state = load(&path).unwrap();
    assert_eq!(state.resolved(), &ResolvedTheme::default());
    apply_and_save(&mut state, &path, LIGHT).unwrap();
    let restored = load(&path).unwrap();
    assert_eq!(restored.resolved(), state.resolved());
    assert_eq!(restored.source(), Some(LIGHT));
    assert_eq!(
        apply_and_save(&mut state, &path, LIGHT).unwrap(),
        ApplyOutcome::Unchanged
    );
}

#[test]
fn failed_validation_preserves_disk_memory_and_revision() {
    let scratch = ScratchDir::new("appearance-invalid");
    let path = scratch.path().join(THEME_FILE);
    let mut state = Appearance::default();
    apply_and_save(&mut state, &path, LIGHT).unwrap();
    let before = state.clone();
    assert!(matches!(
        apply_and_save(&mut state, &path, "version = 99\nname = 'Invalid'"),
        Err(AppearanceError::Invalid(_))
    ));
    assert_eq!(state.resolved(), before.resolved());
    assert_eq!(state.revision(), before.revision());
    assert_eq!(state.source(), before.source());
    assert_eq!(std::fs::read_to_string(path).unwrap(), LIGHT);
}

#[test]
fn failed_install_preserves_memory_and_removes_temporary_file() {
    let scratch = ScratchDir::new("appearance-write-failure");
    let path = scratch.path().join(THEME_FILE);
    std::fs::create_dir(&path).unwrap();
    let mut state = Appearance::default();
    assert!(matches!(
        apply_and_save(&mut state, &path, LIGHT),
        Err(AppearanceError::Io(_))
    ));
    assert_eq!(state.resolved(), &ResolvedTheme::default());
    assert_eq!(state.revision(), 0);
    assert_eq!(state.source(), None);
    assert!(path.is_dir());
    assert!(
        !scratch
            .path()
            .join("appearance.toml.quantick-appearance.tmp")
            .exists()
    );
}

#[test]
fn malformed_load_is_reported_without_repairing_the_users_file() {
    let scratch = ScratchDir::new("appearance-load-failure");
    let path = scratch.path().join(THEME_FILE);
    std::fs::write(&path, "invalid TOML").unwrap();
    assert!(matches!(load(&path), Err(AppearanceError::Invalid(_))));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "invalid TOML");
}

#[test]
fn saves_off_gate_refuses_the_entire_theme_change() {
    use quantick_workspace::write_refusal::{WritesRefused, refuse_writes_on_this_thread};
    let scratch = ScratchDir::new("appearance-refused");
    let path = scratch.path().join(THEME_FILE);
    let mut state = Appearance::default();
    std::fs::write(&path, DARK).unwrap();
    refuse_writes_on_this_thread(Some(WritesRefused {
        hooks: vec!["QUANTICK_UNKNOWN_TEST".into()],
    }));
    let result = apply_and_save(&mut state, &path, LIGHT);
    refuse_writes_on_this_thread(None);
    assert!(matches!(result, Err(AppearanceError::Io(_))));
    assert_eq!(state.resolved(), &ResolvedTheme::default());
    assert_eq!(std::fs::read_to_string(path).unwrap(), DARK);
}

#[test]
fn a_theme_from_a_newer_build_is_never_written_over_or_hidden() {
    let newer = format!(
        "version = {}\nname = 'Future'\nunknown_key = 1\n",
        quantick_appearance::THEME_VERSION + 1
    );
    for file in [THEME_FILE, "appearance.toml.choice.toml"] {
        let scratch = ScratchDir::new("appearance-newer");
        let written = scratch.path().join(file);
        std::fs::write(&written, &newer).unwrap();
        let mut store = AppearanceStore::open(scratch.path().join(THEME_FILE));
        assert_eq!(store.builtin(), Some(Builtin::Dark), "{file}");
        assert!(store.load_failed() && !store.writes_enabled(), "{file}");

        assert!(store.apply_candidate(LIGHT, true).is_err(), "{file}");
        assert!(
            store.apply_builtin(Builtin::Light, true).is_err(),
            "{file}: a saved choice beside it would hide it"
        );
        store.apply_builtin(Builtin::Light, false).unwrap();

        assert_eq!(std::fs::read_to_string(&written).unwrap(), newer, "{file}");
        let files = std::fs::read_dir(scratch.path()).unwrap().count();
        assert_eq!(files, 1, "{file}: nothing written beside it");
        let notice = crate::versioned_store::notice(&written).expect("the trader is told");
        assert!(notice.contains("a newer quantick wrote it"), "{notice}");
        assert!(notice.contains(file), "{notice}");
    }
}
