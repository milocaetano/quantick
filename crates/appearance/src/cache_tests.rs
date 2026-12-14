use super::*;
#[test]
fn changes_build_once_and_only_font_changes_reinstall_roles() {
    let mut state = Appearance::default();
    let mut cache = RenderCache::new(0);
    assert_eq!(cache.refresh(&state, |_| 1), Some(true));
    assert_eq!(
        cache.refresh(&state, |_| panic!("warm frame rebuilt")),
        None
    );
    state.apply(crate::LIGHT).unwrap();
    assert_eq!(cache.refresh(&state, |_| 2), Some(false));
    state
        .apply("version=1\nname='Modest'\n[typography.body]\nsize=13.5")
        .unwrap();
    assert_eq!(cache.refresh(&state, |_| 3), Some(true));
    assert_eq!(cache.value, 3);
}
