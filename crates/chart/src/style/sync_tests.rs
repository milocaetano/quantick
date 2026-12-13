use super::*;
#[test]
fn theme_and_override_changes_are_the_only_resolution_inputs() {
    let mut sync = ChartThemeSync::default();
    let mut style = ChartStyle::default();
    let mut appearance = quantick_appearance::Appearance::default();
    assert!(!sync.sync(&mut style, &appearance));
    assert!(!sync.sync(&mut style, &appearance));
    appearance.apply(quantick_appearance::LIGHT).unwrap();
    assert!(sync.sync(&mut style, &appearance));
    assert!(!sync.sync(&mut style, &appearance));
    style = ChartStyle::default();
    assert!(sync.sync(&mut style, &appearance));
}
