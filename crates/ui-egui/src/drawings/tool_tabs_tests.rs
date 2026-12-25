use super::*;

/// A tool that declares a tab gets one, and a tab here belongs to a
/// tool that declares it: the two halves live in two crates now.
#[test]
fn every_declared_tab_has_its_widgets_and_no_widgets_lack_a_tool() {
    for tool in quantick_drawings::DRAWING_TOOLS {
        assert_eq!(
            tool.extra_tab().is_some(),
            tab_drawer(tool.id()).is_some(),
            "{}: the declared tab and the window's widgets disagree",
            tool.id()
        );
    }
}
