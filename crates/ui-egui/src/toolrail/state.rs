//! Thin host reads and intents over the catalog-owned tool rail.
use super::{Intent, RailControl, Tool, ToolRail, ToolboxDock};
#[cfg(test)]
use quantick_drawings::DrawingTool;
use eframe::egui;
pub(crate) trait ToolRailExt {
    #[cfg(test)]
    fn new_rail() -> Self;
    fn tool(&self) -> Tool;
    fn visible(&self) -> bool;
    fn dock(&self) -> ToolboxDock;
    fn set_dock(&mut self, dock: ToolboxDock);
    fn set_visible(&mut self, visible: bool);
    fn painted_controls(&self) -> Vec<RailControl>;
    fn drag_active(&self) -> bool;
    fn toggle_visible(&mut self);
    fn arm(&mut self, tool: Tool);
    fn pick(&mut self, tool: Tool);
    fn put_down(&mut self) -> bool;
    #[cfg(test)]
    fn favorites(&self) -> &[DrawingTool];
    #[cfg(test)]
    fn is_favorite(&self, tool: DrawingTool) -> bool;
    #[cfg(test)]
    fn toggle_favorite(&mut self, tool: DrawingTool);
    fn take_favorites_change(&mut self) -> bool;
    fn set_favorites(&mut self, ids: &[String]) -> Vec<String>;
    fn repeat(&self) -> bool;
    fn magnet(&self) -> bool;
    fn take_magnet_request(&mut self) -> Option<bool>;
    fn magnet_painted(&self) -> bool;
    fn handle_keys(&mut self, ctx: &egui::Context);
    #[cfg(test)]
    fn set_repeat(&mut self, repeat: bool);
    #[cfg(test)]
    fn magnet_button_rect(&self) -> Option<egui::Rect>;
    #[cfg(test)]
    fn button_rect(&self, tool: Tool) -> Option<egui::Rect>;
    #[cfg(test)]
    fn objects_button_rect(&self) -> Option<egui::Rect>;
    #[cfg(test)]
    fn flyout_row_rect(&self, tool: DrawingTool) -> Option<egui::Rect>;
}
impl ToolRailExt for ToolRail {
    #[cfg(test)]
    fn new_rail() -> Self {
        Self::new(super::View::default(), super::effects)
            .in_slots(&[quantick_ui_model::Slot::EdgePanels])
    }
    fn tool(&self) -> Tool {
        self.model_state.tool
    }
    fn visible(&self) -> bool {
        self.model_state.visible
    }
    fn dock(&self) -> ToolboxDock {
        self.model_state.dock
    }
    fn set_dock(&mut self, dock: ToolboxDock) {
        self.update(Intent::SetDock(dock));
    }
    fn set_visible(&mut self, visible: bool) {
        self.update(Intent::SetVisible(visible));
        if !visible {
            self.view.last_stage = None;
            self.view.last_band = None;
        }
    }
    fn painted_controls(&self) -> Vec<RailControl> {
        self.model_state
            .painted_controls(self.view.last_stage, self.view.last_band)
    }
    fn drag_active(&self) -> bool {
        self.model_state.dragging
    }
    fn toggle_visible(&mut self) {
        self.set_visible(!self.visible());
    }
    fn arm(&mut self, tool: Tool) {
        self.update(Intent::Arm(tool));
    }
    fn pick(&mut self, tool: Tool) {
        self.update(Intent::Pick(tool));
    }
    fn put_down(&mut self) -> bool {
        let (tool, armed) = self.tool().put_down();
        self.arm(tool);
        armed
    }
    #[cfg(test)]
    fn favorites(&self) -> &[DrawingTool] {
        &self.model_state.favorites
    }
    #[cfg(test)]
    fn is_favorite(&self, tool: DrawingTool) -> bool {
        self.model_state.favorites.contains(&tool)
    }
    #[cfg(test)]
    fn toggle_favorite(&mut self, tool: DrawingTool) {
        self.update(Intent::ToggleFavorite(tool));
    }
    fn take_favorites_change(&mut self) -> bool {
        let changed = self.model_state.favorites_changed;
        self.update(Intent::AcknowledgeFavorites);
        changed
    }
    fn set_favorites(&mut self, ids: &[String]) -> Vec<String> {
        let response = self.update(Intent::RestoreFavorites(ids.to_vec()));
        response
            .model_effects
            .into_iter()
            .find_map(|effect| {
                if let quantick_ui_model::HostEffect::ToolRail(effects) = effect {
                    effects.into_iter().find_map(|effect| match effect {
                        quantick_ui_model::tool_rail::Effect::UnknownFavorites(ids) => Some(ids),
                        _ => None,
                    })
                } else {
                    None
                }
            })
            .unwrap_or_default()
    }
    fn repeat(&self) -> bool {
        self.model_state.repeat
    }
    fn magnet(&self) -> bool {
        self.model_state.magnet
    }
    fn take_magnet_request(&mut self) -> Option<bool> {
        let request = self.model_state.magnet_request;
        self.update(Intent::AcknowledgeMagnet);
        request
    }
    fn magnet_painted(&self) -> bool {
        self.model_state.magnet_painted(self.view.last_stage)
    }
    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.memory(|memory| memory.focused().is_some()) {
            return;
        }
        let armed = ctx.input(|input| {
            let held = input.modifiers;
            let chord = quantick_ui_model::tool_rail::Chord {
                shift: held.shift,
                ctrl: held.ctrl,
                command: held.command,
                alt: held.alt,
            };
            self.model_state.keyed_tool(chord, |shortcut| {
                crate::drawings::shortcut_key(shortcut).is_some_and(|key| {
                    input.events.iter().any(|event| {
                        matches!(event, egui::Event::Key { key: pressed, pressed: true, repeat: false, .. } if *pressed == key)
                    })
                })
            })
        });
        if let Some(tool) = armed {
            self.update(Intent::Pick(tool));
        }
    }
    #[cfg(test)]
    fn set_repeat(&mut self, repeat: bool) {
        self.update(Intent::SetRepeat(repeat));
    }
    #[cfg(test)]
    fn magnet_button_rect(&self) -> Option<egui::Rect> {
        self.view.magnet_rect
    }
    #[cfg(test)]
    fn button_rect(&self, tool: Tool) -> Option<egui::Rect> {
        self.view
            .button_rects
            .iter()
            .flatten()
            .find_map(|(candidate, rect)| (*candidate == tool).then_some(*rect))
    }
    #[cfg(test)]
    fn objects_button_rect(&self) -> Option<egui::Rect> {
        self.view.objects_rect
    }
    #[cfg(test)]
    fn flyout_row_rect(&self, tool: DrawingTool) -> Option<egui::Rect> {
        self.view
            .flyout_rects
            .iter()
            .find_map(|(candidate, rect)| (*candidate == tool).then_some(*rect))
    }
}
