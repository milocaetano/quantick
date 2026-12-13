use super::*;

/// A capsule for a toolbar under test: the flow pane alone, saved.
pub(crate) fn model() -> CapsuleModel<'static> {
    CapsuleModel {
        tree: crate::canvas_layout::LAYOUT_PRESETS[0].tree,
        workspace: "Default",
        colour: None,
        unsaved: false,
        layout_unsaved: false,
        revert: &RevertSlot::Empty,
        menu_open: false,
        popover_open: false,
        add_open: false,
        compact: false,
    }
}
