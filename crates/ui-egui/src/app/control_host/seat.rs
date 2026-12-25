//! The gateway's seat on the window and its opt-in launch hooks.

use super::ControlAccess;

#[cfg(any(feature = "control-harness", test))]
pub(crate) use quantick_shell_runtime::control_hosting::launch::ControlLaunch;
#[cfg(any(feature = "control-harness", test))]
pub(crate) use quantick_shell_runtime::control_hosting::launch::{
    CONTROL_EVIDENCE_HOOK_FRAMES, EvidenceStep, LaunchScenarios, NotificationStep,
};

/// The ordinary local gateway and its opt-in launch scenarios.
pub(crate) struct ControlState {
    pub(crate) control_access: Option<ControlAccess>,
    #[cfg(any(feature = "control-harness", test))]
    pub(crate) scenarios: LaunchScenarios,
}

/// The temporary range's visible action button on the tab on screen, if the
/// current frame has laid it out. Test support over the window's own roots.
#[cfg(test)]
pub(crate) fn control_quick_range(
    app: &crate::app::QuantickApp,
) -> Option<crate::surfaces::drawing_chrome::QuickRangeControl> {
    use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
    app.surfaces
        .drawing_chrome
        .quick_range_read()
        .control(app.runtime.tabs.id_at(app.runtime.tabs.active_index()))
}

#[cfg(any(feature = "control-harness", test))]
impl ControlState {
    pub(crate) fn apply_launch(
        &mut self,
        launch: ControlLaunch,
        panel: &mut crate::surfaces::access_panel::AccessPanelSurface,
    ) {
        if launch.panel && self.control_access.is_some() {
            panel.update(quantick_ui_model::access_panel::Intent::Open);
        }
        if let Some(scopes) = launch.scopes
            && let Some(access) = self.control_access.as_mut()
            && let Err(error) = access.configure_scopes(&scopes)
        {
            tracing::warn!(
                target: "quantick::control",
                event_code = "CONTROL_SCOPE_HOOK_REFUSED",
                error = %error,
                "QUANTICK_CONTROL_SCOPES named something this build does not register"
            );
        }
        self.scenarios = launch.scenarios;
    }

    /// Take the pending evidence request, expanded against the grants the
    /// gateway holds now.
    pub(crate) fn prepare_evidence(
        &mut self,
        access: &ControlAccess,
    ) -> Option<quantick_shell_runtime::control_hosting::launch::EvidenceCapture> {
        self.scenarios.prepare_evidence(
            || {
                access
                    .readable_scopes()
                    .into_iter()
                    .map(|scope| scope.to_string())
                    .collect()
            },
            access.grants_screenshot(),
        )
    }
}

#[cfg(any(feature = "control-harness", test))]
quantick_feed::hooks::declare_hooks![
    "QUANTICK_CONTROL_ANNOTATE",
    "QUANTICK_CONTROL_EVIDENCE",
    "QUANTICK_CONTROL_MARK",
    "QUANTICK_CONTROL_NOTIFY",
    "QUANTICK_CONTROL_PANEL",
    "QUANTICK_CONTROL_SCOPES"
];
