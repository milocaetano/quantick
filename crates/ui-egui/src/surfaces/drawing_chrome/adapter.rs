//! Typed host access to the catalog-owned drawing chrome.
use super::*;

pub(crate) trait DrawingChromeExt {
    /// Borrow the owner to change it: the writes are [`Chrome`]'s methods.
    fn edit(&mut self) -> Chrome<'_>;
    fn quick_range_read(&self) -> quick_range::Read<'_>;
    fn quick_range(&mut self) -> quick_range::QuickRange<'_>;

    /// Whether anything here is on screen or about to be, so the host knows
    /// whether the env slices only an open surface reads are worth building.
    ///
    /// The manager alone, because it is the only piece whose slice costs an
    /// allocation and whose visibility does not follow the selection: the
    /// rest read borrowed fields the host has in hand either way.
    fn manager_open(&self) -> bool;
    fn inspector_pinned(&self) -> bool;
    fn inline_text_editing(&self) -> Option<usize>;
    #[cfg(test)]
    fn remembered_inspector_position(&self) -> Option<[f32; 2]>;
    fn inspector_open(&self) -> bool;
    fn inline_edit_is_on(&self, tab: u64, side: PaneSide) -> bool;

    fn menu_target(&self) -> Option<u64>;
    fn delete_confirm(&self) -> bool;
    #[cfg(test)]
    fn inspector_pos(&self) -> Option<egui::Pos2>;
    #[cfg(test)]
    fn inspector_moved(&self) -> bool;
    #[cfg(test)]
    fn inspector_pin_touched(&self) -> bool;
    #[cfg(test)]
    fn context_bar(&self) -> &crate::drawings::context_bar::ContextBar;
    #[cfg(test)]
    fn context_bar_mut(&mut self) -> &mut crate::drawings::context_bar::ContextBar;
    #[cfg(test)]
    fn context_bar_rect(&self) -> Option<egui::Rect>;
    #[cfg(test)]
    fn inspector_pin_rect(&self) -> Option<egui::Rect>;
    #[cfg(test)]
    fn manager_action_rects(&self) -> &[(usize, &'static str, egui::Rect)];
    #[cfg(any(feature = "drawing-harness", test))]
    fn scenario(
        &mut self,
        intent: quantick_ui_model::drawing_chrome::scenario::Intent,
    ) -> Option<quantick_ui_model::drawing_chrome::scenario::Effect>;
}
impl DrawingChromeExt for Owner {
    fn edit(&mut self) -> Chrome<'_> {
        Chrome {
            session: Session::Host(&mut self.model_state),
            view: &mut self.view,
        }
    }
    fn quick_range_read(&self) -> quick_range::Read<'_> {
        quick_range::Read {
            state: &self.model_state.quick_range,
            view: &self.view.quick_range,
        }
    }

    fn quick_range(&mut self) -> quick_range::QuickRange<'_> {
        QuickRange::new(
            Session::Host(&mut self.model_state),
            &mut self.view.quick_range,
        )
    }
    fn manager_open(&self) -> bool {
        self.model_state.core.manager.open
    }
    fn inspector_pinned(&self) -> bool {
        self.model_state.core.shared.pinned
    }
    fn inline_text_editing(&self) -> Option<usize> {
        self.model_state.core.inline.editing_index()
    }
    #[cfg(test)]
    fn remembered_inspector_position(&self) -> Option<[f32; 2]> {
        self.model_state.inspector.remembered_position()
    }
    fn inspector_open(&self) -> bool {
        self.model_state.core.shared.open
    }
    fn inline_edit_is_on(&self, tab: u64, side: PaneSide) -> bool {
        self.model_state
            .core
            .inline
            .target()
            .is_some_and(|(edit_tab, edit_side, _)| edit_tab == tab && edit_side == side)
    }

    fn menu_target(&self) -> Option<u64> {
        self.model_state
            .core
            .menu_ask
            .as_ref()
            .map(|(pane, _)| *pane)
    }
    fn delete_confirm(&self) -> bool {
        self.model_state.core.shared.delete_confirm
    }
    #[cfg(test)]
    fn inspector_pos(&self) -> Option<egui::Pos2> {
        self.model_state
            .inspector
            .pos
            .map(|[x, y]| egui::pos2(x, y))
    }
    #[cfg(test)]
    fn inspector_moved(&self) -> bool {
        self.model_state.inspector.moved
    }
    #[cfg(test)]
    fn inspector_pin_touched(&self) -> bool {
        self.model_state.inspector.pin_touched
    }
    #[cfg(test)]
    fn context_bar(&self) -> &crate::drawings::context_bar::ContextBar {
        &self.view.bar.bar
    }
    #[cfg(test)]
    fn context_bar_mut(&mut self) -> &mut crate::drawings::context_bar::ContextBar {
        &mut self.view.bar.bar
    }
    #[cfg(test)]
    fn context_bar_rect(&self) -> Option<egui::Rect> {
        self.view.bar.last_drawn_rect
    }
    #[cfg(test)]
    fn inspector_pin_rect(&self) -> Option<egui::Rect> {
        self.view.inspector.pin_rect
    }
    #[cfg(test)]
    fn manager_action_rects(&self) -> &[(usize, &'static str, egui::Rect)] {
        &self.view.manager_rects
    }
    #[cfg(any(feature = "drawing-harness", test))]
    fn scenario(
        &mut self,
        intent: quantick_ui_model::drawing_chrome::scenario::Intent,
    ) -> Option<quantick_ui_model::drawing_chrome::scenario::Effect> {
        self.edit().emit(Intent::Scenario(intent)).take_scenario()
    }
}
