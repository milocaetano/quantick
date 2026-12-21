//! The control plane's port onto the window, split by capability family.
//!
//! The gateway, every registered handler and every projector depend on these
//! traits, never on [`super::QuantickApp`]. A handler or projector is generic
//! over the narrowest families it uses — `fn handler<P: TabsPort + ?Sized>` —
//! and is registered instantiated at [`ControlWindow`], so the compiler refuses
//! a handler that reaches a family its signature does not name, and a test
//! drives it with a fake window that implements only those families.

mod app_adapter;
mod chrome_reads;
mod seat;
mod views;

pub(crate) use super::workspace_runtime::WorkspaceRuntime;
pub(crate) use app_adapter::close_widget;
pub(crate) use chrome_reads::{ChromeDrawn, ChromeReads};
pub(crate) use quantick_shell_runtime::health::HealthReads;
#[cfg(any(feature = "control-harness", test))]
pub(crate) use seat::ControlLaunch;
pub(super) use seat::ControlState;
#[cfg(any(feature = "control-harness", test))]
pub(crate) use seat::HOOKS;
#[cfg(test)]
pub(super) use seat::LaunchScenarios;
#[cfg(test)]
pub(crate) use seat::control_quick_range;
#[cfg(any(feature = "control-harness", test))]
pub(super) use seat::{CONTROL_EVIDENCE_HOOK_FRAMES, EvidenceStep, NotificationStep};
pub(crate) use views::{TabReads, TabsMut};

use super::workspace_calls::WorkspaceCalls;

/// The window as the gateway holds it: every family at once, `'static`
/// because the projection registry is keyed on the type it reads.
pub(crate) type ControlWindow = dyn ControlPort;

/// The gateway's access seat over this window.
pub(crate) type ControlAccess =
    quantick_shell_runtime::control_hosting::gateway::ControlAccess<ControlWindow>;

/// Every family together — what the gateway itself needs to dispatch any
/// capability. Handlers never take this; they name their families.
pub(crate) trait ControlPort: TabsPort + ChromePort + HealthPort + GatewayPort {}

impl<T> ControlPort for T where T: TabsPort + ChromePort + HealthPort + GatewayPort + ?Sized {}

/// Tabs and panes, read: the markets, their config and drawing defaults.
pub(crate) trait TabsPort {
    fn tab_reads(&self) -> TabReads<'_>;
}

/// The window's tab directory, which every tab-scoped family resolves by.
impl quantick_control_handlers::TabDirectory for dyn ControlPort {
    fn active_tab_index(&self) -> usize {
        self.tab_reads().tabs().active_index()
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        self.tab_reads().tabs().position(tab_id)
    }
    fn tab_id_at(&self, index: usize) -> u64 {
        self.tab_reads().tabs().id_at(index)
    }
}

/// Chrome and layout: what the window drew around the tab on screen.
pub(crate) trait ChromePort:
    quantick_control_handlers::market_windows::NativeWindowHost
{
    fn chrome_reads(&self) -> ChromeReads<'_>;
}

/// Health and history: what the window measures, how far it reaches back,
/// and the session flags an operator reads back after setting them.
pub(crate) trait HealthPort {
    fn health_reads(&self) -> HealthReads<'_>;
}

/// The gateway's own seat on the window, and the doors every in-window
/// caller (the hotkey, the launch hooks, the tests) invokes an action by.
pub(crate) trait GatewayPort {
    /// Where the gateway lives between calls: taken out for the length of
    /// one action, so the action can borrow the window.
    fn gateway_slot(&mut self) -> &mut Option<ControlAccess>;
    /// This window as the object the gateway dispatches over.
    fn as_window(&mut self) -> &mut ControlWindow;
    /// The workspace this window shows, to read: its layouts and its book.
    fn workspace(&self) -> &WorkspaceRuntime;
    /// The desk, book, layout, paper and route owners, lent for one act.
    fn workspace_calls(&mut self) -> WorkspaceCalls<'_>;
    /// Export and import by path, past the dialog no scripted run can drive:
    /// no registered call takes a path, by design.
    #[cfg(any(feature = "scenario-harness", test))]
    fn workspace_file(&mut self) -> super::arrangement_adapter::WorkspaceBundleAdapter<'_>;
    /// Tabs and panes, changed: the tab or pane an action targets, built by
    /// the owners [`Self::workspace_calls`] lends.
    fn tabs_mut(&mut self) -> TabsMut<'_> {
        self.workspace_calls().tabs_mut()
    }
    /// The chart-layer owner the calls lend.
    fn layers(
        &mut self,
    ) -> quantick_shell_runtime::layer_wiring::LayerWiring<'_, crate::shell::EguiShell> {
        self.workspace_calls().layers()
    }
    fn workspace_bundle_adapter(
        &mut self,
    ) -> super::arrangement_adapter::WorkspaceBundleAdapter<'_> {
        self.workspace_calls().into_bundle_adapter()
    }
    fn arrangement_adapter(&mut self) -> super::arrangement_adapter::ArrangementAdapter<'_> {
        self.workspace_calls().into_bundle_adapter().arrangement
    }
    fn layout_adapter(&mut self) -> super::layout_wiring::LayoutAdapter<'_> {
        self.workspace_calls().into_layout()
    }
    fn indicator_wiring(&mut self) -> super::indicator_wiring::IndicatorWiring<'_> {
        self.workspace_calls().bound().into_wiring()
    }
    /// The indicator owners the control calls land on, over the bound workspace.
    #[cfg(test)]
    fn indicator_owners(&mut self) -> super::workspace_calls::WorkspaceOwners<'_> {
        self.workspace_calls().owners()
    }
    /// Run one desk write over the live window; `true` once it reached the disk.
    fn commit_desk(&mut self, write: quantick_workspace::workspace_commit::DeskWrite) -> bool {
        self.workspace_calls().commit_desk(write)
    }

    /// Invoke one registered control action from inside the application,
    /// attributed to the human at this window (or to automation when a
    /// control trace replays it). The hotkey, the `QUANTICK_CONTROL_MARK`
    /// hook and the tests all arrive here; there is no second path.
    fn control_action(
        &mut self,
        capability_id: &str,
        capability_version: u32,
        origin: quantick_control_wire::local_invoke::ActionOrigin,
        input: serde_json::Value,
    ) -> Result<serde_json::Value, quantick_control::error::ControlError> {
        lend_gateway(self, |access, desk| {
            let window = desk.as_window();
            access.invoke_local_action(window, capability_id, capability_version, input, origin)
        })
        .unwrap_or_else(not_installed)
    }

    /// Run one command a surface invoked as the trader's hand, through the
    /// shell's drain into the same registry an agent's call reaches.
    fn invoke_by_hand(
        &mut self,
        invoke: quantick_control_wire::command::Invoke,
    ) -> Result<serde_json::Value, quantick_control::error::ControlError> {
        lend_gateway(self, |access, desk| {
            access.invoke_by_hand(desk.as_window(), invoke)
        })
        .unwrap_or_else(not_installed)
    }

    /// Invoke one registered action as an *agent* would, from inside this
    /// window, so what it places carries a real assistant's attribution
    /// without a client on the socket; `origin` says who the caller is.
    #[cfg(any(feature = "control-harness", feature = "scenario-harness", test))]
    fn agent_action(
        &mut self,
        capability_id: &str,
        input: serde_json::Value,
        origin: fn(
            Box<quantick_control::envelope::ActorContext>,
        ) -> quantick_control_wire::local_invoke::ActionOrigin,
    ) -> Result<serde_json::Value, quantick_control::error::ControlError> {
        lend_gateway(self, |access, desk| {
            let Some(actor) = access.hook_agent_actor() else {
                return Err(quantick_control::error::ControlError::invalid_request(
                    "this window has no control identity to act with",
                ));
            };
            let origin = origin(Box::new(actor));
            access.invoke_local_action(desk.as_window(), capability_id, 1, input, origin)
        })
        .unwrap_or_else(not_installed)
    }

    /// A hook's action as an agent, `origin` saying which kind of hook, its
    /// failure reported where a scripted run sees it: nothing else would.
    #[cfg(any(feature = "control-harness", feature = "scenario-harness", test))]
    fn run_hook_action(
        &mut self,
        capability_id: &str,
        input: serde_json::Value,
        origin: fn(
            Box<quantick_control::envelope::ActorContext>,
        ) -> quantick_control_wire::local_invoke::ActionOrigin,
    ) {
        if let Err(error) = self.agent_action(capability_id, input, origin) {
            tracing::warn!(
                target: "quantick::control",
                event_code = "CONTROL_HOOK_ACTION_FAILED",
                capability = capability_id,
                error_code = %error.code,
                error = %error.message,
                "a hook could not run its action"
            );
        }
    }

    /// The mark hotkey's body: `attention.mark.create` with the resolved
    /// cursor target, attributed to the human.
    fn take_mark(&mut self, note: Option<String>) {
        let mut input = serde_json::Map::new();
        if let Some(note) = note {
            input.insert("note".to_owned(), serde_json::Value::String(note));
        }
        match self.control_action(
            quantick_control_wire::attention::MARK_CAPABILITY_ID,
            quantick_control_wire::attention::MARK_CAPABILITY_VERSION,
            quantick_control_wire::local_invoke::ActionOrigin::Human,
            serde_json::Value::Object(input),
        ) {
            Ok(result) => tracing::info!(
                target: "quantick::control",
                event_code = "CONTROL_MARK_TAKEN",
                sequence = %result["sequence"],
                "mark taken"
            ),
            Err(error) => tracing::warn!(
                target: "quantick::control",
                event_code = "CONTROL_MARK_REFUSED",
                code = %error.code,
                "mark refused"
            ),
        }
    }
}

/// Lend the gateway out of its slot for one act over the window, then put it
/// back whatever the act returns; with no gateway installed nothing runs.
pub(crate) fn lend_gateway<D: GatewayPort + ?Sized, R>(
    desk: &mut D,
    act: impl FnOnce(&mut ControlAccess, &mut D) -> R,
) -> Option<R> {
    let mut access = desk.gateway_slot().take()?;
    let outcome = act(&mut access, desk);
    *desk.gateway_slot() = Some(access);
    Some(outcome)
}

pub(super) fn not_installed<T>() -> Result<T, quantick_control::error::ControlError> {
    Err(quantick_control::error::ControlError::invalid_request(
        "control access is not installed",
    ))
}

#[cfg(test)]
pub(crate) mod tests;
