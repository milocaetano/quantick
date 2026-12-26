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
#[cfg(any(feature = "harness", test))]
pub(crate) use seat::ControlLaunch;
pub(super) use seat::ControlState;
#[cfg(any(feature = "harness", test))]
pub(crate) use seat::HOOKS;
#[cfg(test)]
pub(super) use seat::LaunchScenarios;
#[cfg(test)]
pub(crate) use seat::control_quick_range;
#[cfg(any(feature = "harness", test))]
pub(super) use seat::{CONTROL_EVIDENCE_HOOK_FRAMES, EvidenceStep, NotificationStep};
pub(crate) use views::{TabReads, TabsMut};

use super::arrangement_adapter::{ArrangementAdapter, WorkspaceBundleAdapter, WorkspaceOwners};
use quantick_control_wire::command::Invoke;
use quantick_control_wire::local_invoke::ActionOrigin::Human;
use quantick_shell_runtime::hand_calls::{Hand, HandResult};

/// The window as the gateway holds it: every family at once, `'static`
/// because the projection registry is keyed on the type it reads.
pub(crate) type ControlWindow = dyn GatewayPort;

/// The gateway's access seat over this window.
pub(crate) type ControlAccess =
    quantick_shell_runtime::control_hosting::gateway::ControlAccess<ControlWindow>;

impl Hand for ControlWindow {
    fn invoke(&mut self, call: Invoke) -> HandResult {
        self.control_action(call.id, call.version, Human, call.input)
    }
}

/// The window's write lend, over the workspace it shows: the one `Lend`
/// blanket (lend.rs) lends each family its part.
impl quantick_control_handlers::lend::WorkspaceLender for ControlWindow {
    type Calls<'a> = WorkspaceOwners<'a>;
    fn calls(&mut self) -> WorkspaceOwners<'_> {
        self.owners()
    }
}

/// Tabs and panes, read: the markets, their config and drawing defaults.
pub(crate) trait TabsPort {
    fn tab_reads(&self) -> TabReads<'_>;
}

/// The window's tab directory, which every tab-scoped family resolves by.
impl quantick_control_handlers::TabDirectory for ControlWindow {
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
/// It brings every family, since the gateway dispatches any capability; name
/// the narrower ports where they are enough.
pub(crate) trait GatewayPort: TabsPort + ChromePort + HealthPort {
    /// Where the gateway lives between calls: taken out for the length of
    /// one action, so the action can borrow the window.
    fn gateway_slot(&mut self) -> &mut Option<ControlAccess>;
    /// This window as the object the gateway dispatches over.
    fn as_window(&mut self) -> &mut ControlWindow;
    /// The workspace this window shows, to read: its layouts and its book.
    fn workspace(&self) -> &WorkspaceRuntime;
    /// The owners that paint nothing, over the bound workspace, lent for one act.
    fn owners(&mut self) -> WorkspaceOwners<'_>;
    /// Tabs and panes, changed: the tab or pane an action targets.
    fn tabs_mut(&mut self) -> TabsMut<'_> {
        let owners = self.owners();
        let runtime = owners.runtime;
        let reach = &mut runtime.history.history_reach;
        TabsMut::new(&mut runtime.tabs, owners.config, reach)
    }
    /// The chart-layer owner.
    fn layers(
        &mut self,
    ) -> quantick_shell_runtime::layer_wiring::LayerWiring<'_, crate::shell::EguiShell> {
        let owners = self.owners();
        quantick_shell_runtime::layer_wiring::LayerWiring::of(owners.runtime, owners.chart_settings)
    }
    fn workspace_bundle_adapter(&mut self) -> WorkspaceBundleAdapter<'_> {
        self.owners().into_bundle()
    }
    fn arrangement_adapter(&mut self) -> ArrangementAdapter<'_> {
        self.workspace_bundle_adapter().arrangement
    }
    fn layout_adapter(&mut self) -> super::layout_wiring::LayoutAdapter<'_> {
        let owners = self.owners();
        let chrome = owners.chrome.layout;
        quantick_shell_runtime::workspace_owners::layout_adapter(owners.runtime, chrome)
    }
    /// Run one desk write over the live window; `true` once it reached the disk.
    fn commit_desk(&mut self, write: quantick_workspace::workspace_commit::DeskWrite) -> bool {
        self.owners().commit_desk(write)
    }

    /// Invoke one registered control action from inside the application,
    /// attributed to `origin`. The hand arrives through [`Hand::invoke`] and
    /// a hook through [`Self::run_hook_action`].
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

    /// A hook's action as an agent, `origin` saying which kind of hook, its
    /// failure reported where a scripted run sees it: nothing else would.
    #[cfg(any(feature = "harness", test))]
    fn run_hook_action(
        &mut self,
        call: Invoke,
        origin: fn(
            Box<quantick_control::envelope::ActorContext>,
        ) -> quantick_control_wire::local_invoke::ActionOrigin,
    ) -> HandResult {
        let outcome = match self.gateway_slot().as_mut() {
            None => not_installed(),
            Some(access) => access.hook_agent_actor().ok_or_else(|| {
                quantick_control::error::ControlError::invalid_request(
                    "this window has no control identity to act with",
                )
            }),
        }
        .and_then(|actor| {
            self.control_action(call.id, call.version, origin(Box::new(actor)), call.input)
        });
        if let Err(error) = &outcome {
            tracing::warn!(
                target: "quantick::control",
                event_code = "CONTROL_HOOK_ACTION_FAILED",
                capability = call.id,
                error_code = %error.code,
                error = %error.message,
                "a hook could not run its action"
            );
        }
        outcome
    }

    /// The mark hotkey's body: `attention.mark.create` on what is under the
    /// pointer, as the trader's hand.
    fn take_mark(&mut self, note: Option<String>) {
        match self
            .as_window()
            .invoke(quantick_control_handlers::attention::by_hand(note))
        {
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

pub(super) const NOT_INSTALLED: &str = "control access is not installed";
pub(super) fn not_installed<T>() -> Result<T, quantick_control::error::ControlError> {
    Err(quantick_control::error::ControlError::invalid_request(
        NOT_INSTALLED,
    ))
}

#[cfg(test)]
pub(crate) mod tests;
