//! The gateway's seat on the window and its opt-in launch hooks.

use super::ControlAccess;

#[cfg(any(feature = "harness", test))]
pub(crate) use quantick_shell_runtime::control_hosting::launch::ControlLaunch;
#[cfg(any(feature = "harness", test))]
pub(crate) use quantick_shell_runtime::control_hosting::launch::{
    CONTROL_EVIDENCE_HOOK_FRAMES, EvidenceStep, LaunchScenarios, NotificationStep,
};

/// The ordinary local gateway and its opt-in launch scenarios.
pub(crate) struct ControlState {
    pub(crate) control_access: Option<ControlAccess>,
    #[cfg(any(feature = "harness", test))]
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

#[cfg(any(feature = "harness", test))]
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

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=<text>`: one **agent-authored label** placed on the first frame at the newest bar, through
    /// `annotate.label.create` with an agent actor — the object every attribution surface is
    /// photographed from: the "assistant" chip in the object manager row, the `Placed by …` line in
    /// the inspector, the robot chip on the context bar, and the "Remove N object(s) placed for
    /// you" button the sweep gesture lives on. Pair with `QUANTICK_DRAWINGS_MANAGER=1` for the
    /// list, or select the object for the context bar
    "QUANTICK_CONTROL_ANNOTATE",
    /// `=<all|1|scope,…>[,screenshot]`: one **evidence bundle** captured on the first frame through
    /// `evidence.capture` — the very read a connected client calls, via
    /// `ControlAccess::invoke_local_read`, so a hooked run and a client run exercise one door.
    /// `all` (or `1`) means every registered snapshot scope the configured grant already reaches,
    /// taken from the registry rather than a list in the hook; anything else is a scope ID; adding
    /// `screenshot` asks for the window to be rasterised as well, which needs `observe.screenshot`
    /// in `QUANTICK_CONTROL_SCOPES` and raises the **screenshot notice** in the acknowledgement
    /// lane (the visible indicator threat-model O-18 requires, and the surface a capture run
    /// photographs). A capture that asked for an image waits up to `CONTROL_EVIDENCE_HOOK_FRAMES`
    /// (~2 s) for the window to present, then captures without one and says so in its coverage. The
    /// manifest goes to the log as `CONTROL_EVIDENCE_CAPTURED` with the evidence ID, content
    /// digest, byte and chunk counts, and how many scopes were captured, omitted, not captured and
    /// unavailable — which is what a scripted validation run asserts on. Nothing is written to disk
    "QUANTICK_CONTROL_EVIDENCE",
    /// `=<1|note>`: a **mark** taken on the first frame through the hotkey's own action
    /// (`attention.mark.create`, Ctrl+M in the app): the journal gets an `attention.mark.created`
    /// event carrying the resolved cursor target — on a first headless frame the pointer is over
    /// nothing, so the target reports unavailability honestly — plus the note (`1` = no note). Pair
    /// with `QUANTICK_CONTROL_ACCESS=1` and an `events.read` / `quantick_read_events` client to
    /// photograph the event; during a replay the mark is also appended to the recording's control
    /// trace sidecar (`<session>.control-trace.jsonl`) and re-injected on the next run of that
    /// recording
    "QUANTICK_CONTROL_MARK",
    /// `=<popup|toast|sound>:<message>`: one **notification** raised on the first frame through
    /// `notify.*` with an agent actor: `popup` opens the assistant's window over the chart (title,
    /// message, `Sent by …`, Dismiss), `toast` posts to the acknowledgement lane, `sound` asks the
    /// platform for its alert (and reports honestly when the build has no audio backend). The rate
    /// limit applies to the hook exactly as to a client, so a third call in a burst is refused
    "QUANTICK_CONTROL_NOTIFY",
    /// `=1`: the **Local agent access** window open at launch — status, the read-scope checkboxes
    /// for the next connection, the enable/disable button, the connected-clients list with
    /// per-client revoke, and the last UI-drain/capture budget line. Otherwise opened from
    /// `window menu > Settings > Manage clients…` (or the title strip's agent pill once enabled),
    /// which a scripted run cannot press. Sends the access panel's own `Intent::Open`
    "QUANTICK_CONTROL_PANEL",
    /// `=<ids>`: which scopes the next connection is granted, by ID — the panel's own checkboxes
    /// without a hand on the mouse, through the same `configure_scopes` call they write.
    /// `all-reads` is the safe default grant, `analyst-tier` the private reads (paper account, user
    /// text, diagnostic logs, evidence, screenshots), `annotate-tier` the whole annotate tier
    /// (chart objects, notifications, sound, scripts), and any comma-separated list of registered
    /// permission IDs is honoured (`all-reads,annotate,annotate.chart`). An unregistered ID is
    /// refused with a `CONTROL_SCOPE_HOOK_REFUSED` log rather than silently dropped. Pair with
    /// `QUANTICK_CONTROL_ACCESS=1`: the profile follows the scopes, so a grant with any private
    /// read raises the ceiling to `analyst` and a grant with any annotate scope to `annotator`, and
    /// the panel's status line says which
    "QUANTICK_CONTROL_SCOPES"
];
