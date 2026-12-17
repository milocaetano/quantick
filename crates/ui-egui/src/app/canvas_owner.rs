//! Lend the canvas family its tab, saved workspace and presentation owners.
use quantick_control_handlers::canvas::owner::CanvasOwner;
use quantick_control_handlers::widgets::WidgetError;
use quantick_workspace::canvas::{CanvasCommand, CanvasRect, CanvasRefusal, CanvasState};
use quantick_workspace::canvas::{Drawn, LayoutPreset};
use quantick_workspace::canvas_layout::recipe_canvas;

use super::workspace_calls::WorkspaceCalls;

impl CanvasOwner for WorkspaceCalls<'_> {
    fn state(&self) -> &CanvasState {
        &self.runtime.active_tab().canvas.state
    }
    fn drawn(&self) -> Drawn {
        self.runtime.active_tab().canvas.drawn()
    }
    fn saved(&self) -> Option<CanvasState> {
        self.runtime
            .workspace
            .files
            .book()
            .saved_recipe(self.runtime.tabs.active_id())
            .map(recipe_canvas)
    }
    fn unsaved(&self) -> bool {
        let tab = self.runtime.tabs.active_id();
        self.runtime.workspace.files.book().unsaved(
            tab,
            quantick_shell_runtime::workspace_owners::live_recipe(self.runtime, tab),
        )
    }
    fn origin(&self) -> (f32, f32) {
        self.runtime.active_tab().ui.floats.origin
    }
    fn monitor(&self, rect: CanvasRect) -> Option<String> {
        crate::floating_panes::monitor_of(rect, self.runtime.active_tab().ui.floats.scale)
    }
    fn pick_layout(&mut self, preset: &'static LayoutPreset) {
        quantick_session::tab::layout::pick(self.runtime.active_tab_mut(), preset);
    }
    fn show_widget(&mut self, id: &'static str) -> Result<(), WidgetError> {
        use quantick_control_handlers::widgets::WidgetOwner;
        super::workspace_runtime::widget_desk(self.runtime, &mut self.surfaces.widgets, self.config)
            .widget(id, Some(true))
            .map(|_| ())
    }
    fn act(
        &mut self,
        saved: Option<&CanvasState>,
        command: CanvasCommand,
    ) -> Result<(bool, Option<u32>), CanvasRefusal> {
        let tab = &mut self.runtime.active_tab_mut().canvas;
        let drawn = tab.drawn();
        let columns = tab.column_painted();
        tab.mirror_split(columns);
        let acted = tab.state.execute(saved, drawn, command);
        tab.mirror_split(false);
        acted
    }
    fn open_window_menu(&mut self) -> bool {
        self.chrome.window_menu.open_from_toolbar()
    }
    fn picker_read(&self) -> quantick_control_wire::workspace::LayoutPickerResult {
        let (workspace, _, marks) = self
            .runtime
            .workspace
            .files
            .book()
            .canvas_layout(self.runtime.tabs.active_id(), self.state());
        let popovers = &self.surfaces.canvas_popovers.model_state;
        quantick_ui_model::layout_picker::read(
            &workspace,
            marks,
            popovers.picker(),
            popovers.projection().layout_open,
        )
    }
}
