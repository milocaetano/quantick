//! `QuantickApp`'s adapter onto the control-plane port families.

use super::{
    ChromeDrawn, ChromePort, ChromeReads, GatewayPort, HealthPort, HealthReads, TabReads, TabsPort,
};
use crate::app::QuantickApp;
use crate::surfaces::replay_browser::ReplayBrowserExt as _;
use quantick_session::window_act::WindowAct;
use quantick_shell_runtime::ui_commands::commands;
use quantick_ui_model::command::{UiCommand, UiCommandPort as _};

impl TabsPort for QuantickApp {
    fn tab_reads(&self) -> TabReads<'_> {
        let runtime = self.runtime.bound(&self.presentation.binding);
        TabReads::new(&runtime.tabs, &self.config)
    }
}

/// A pane's close button closes it through `widget.close`, so the journal
/// hears the trader's close as it hears an agent's; directly without a gateway.
pub(crate) fn close_widget(app: &mut QuantickApp, id: &str) {
    let close = quantick_control_wire::widget::WIDGET_CLOSE_CAPABILITY_ID;
    let input = serde_json::json!({ "id": id });
    if app
        .control_action(
            close,
            1,
            quantick_control_wire::local_invoke::ActionOrigin::Human,
            input,
        )
        .is_err()
    {
        let _ = commands(app.as_window())
            .send(UiCommand::Window(WindowAct::CloseWidget(id.to_owned())));
    }
}

impl ChromePort for QuantickApp {
    fn chrome_reads(&self) -> ChromeReads<'_> {
        let drawn = ChromeDrawn {
            feed_drawn: self.chrome.feed_drawn,
            feed_popup_tab: self.surfaces.feed_notice.model_state.open(),
            replay_day_before: self.surfaces.replay_browser.day_before(),
        };
        let mut reads = ChromeReads::new(
            &self.runtime.tabs,
            &self.runtime.style,
            &self.surfaces.toolrail,
            &self.surfaces.dock.model_state,
            self.runtime.tz,
            &self.surfaces.drawing_chrome,
            drawn,
        );
        reads.alerts_open = self.surfaces.alerts.is_open();
        reads.title_bar = Some(&self.chrome.title_bar);
        reads.window_menu = Some(&self.chrome.window_menu);
        reads.settings = self.surfaces.settings_window.model_state.shown();
        reads.toolbar = &self.chrome.toolbar_controls;
        reads.route = self.runtime.broker.sheet();
        reads
    }
}

impl HealthPort for QuantickApp {
    fn health_reads(&self) -> HealthReads<'_> {
        let save_on_exit = self.runtime.workspace.files.session().save_on_exit();
        HealthReads::new(save_on_exit, &self.health, &self.runtime.history)
    }
}
