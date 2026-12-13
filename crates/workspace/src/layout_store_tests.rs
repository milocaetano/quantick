use super::*;
#[test]
fn blocked_and_debounced_documents_keep_their_once_only_commit_policy() {
    let now = Instant::now();
    let mut store = LayoutStore::new(LayoutBook::default(), PathBuf::from("fixture.toml"), true);
    store.mark_changed(now);
    assert_eq!(store.take_flush(), LayoutSave::Blocked);
    assert_eq!(store.take_flush(), LayoutSave::Wait);
    store.set_blocked(false);
    store.mark_changed(now);
    assert_eq!(store.take_save(now), LayoutSave::Wait);
    assert_eq!(store.take_flush(), LayoutSave::Write);
    assert_eq!(store.take_flush(), LayoutSave::Wait);
}
