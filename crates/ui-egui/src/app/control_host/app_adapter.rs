//! `QuantickApp`'s adapter onto the control-plane port families.

use quantick_control_handlers::home_tab::HomeTab;
use quantick_control_handlers::indicator_host::IndicatorOwner;
use quantick_control_handlers::widgets::WidgetOwner;

use super::{
    Alerts, ChromeDrawn, ChromePort, ChromeReads, ControlAccess, ControlWindow, GatewayPort,
    HealthPort, HealthReads, TabReads, TabsPort, WorkspaceRuntime,
};
use crate::app::QuantickApp;
use crate::app::workspace_calls::WorkspaceCalls;
use crate::surfaces::replay_browser::ReplayBrowserExt as _;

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
        let _ = quantick_control_handlers::widgets::widget(app.as_window(), id, Some(false));
    }
}

impl<'a> From<WorkspaceCalls<'a>> for HomeTab<'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        let shown = quantick_shell_runtime::arrangement_adapter::market_shown(&calls.runtime.tabs);
        HomeTab::new(&mut calls.chrome.title_bar.surface, shown)
    }
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn WidgetOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        let surfaces = &mut calls.surfaces.widgets;
        Box::new(crate::app::workspace_runtime::widget_desk(
            calls.runtime,
            surfaces,
            calls.config,
        ))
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

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn quantick_control_handlers::notify::Attention + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(Alerts::new(calls.surfaces, calls.audio))
    }
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn IndicatorOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.into_wiring())
    }
}

impl GatewayPort for QuantickApp {
    fn gateway_slot(&mut self) -> &mut Option<ControlAccess> {
        &mut self.control.control_access
    }
    fn as_window(&mut self) -> &mut ControlWindow {
        self
    }
    fn workspace(&self) -> &WorkspaceRuntime {
        self.runtime.bound(&self.presentation.binding)
    }
    fn workspace_calls(&mut self) -> WorkspaceCalls<'_> {
        workspace_calls!(self)
    }
    #[cfg(any(feature = "scenario-harness", test))]
    fn workspace_file(&mut self) -> crate::app::arrangement_adapter::WorkspaceBundleAdapter<'_> {
        self.workspace_bundle_adapter()
    }
}
