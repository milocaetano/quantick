//! Binds the headless launch scenario to the window between restoration and its first frame.
use super::GatewayPort;
#[cfg(any(feature = "drawing-harness", test))]
use crate::toolrail::ToolRailExt as _;
#[cfg(any(feature = "scenario-harness", test))]
mod native;

pub(super) fn apply_launch_phase<D: GatewayPort>(
    desk: &mut D,
    #[cfg(any(feature = "scenario-harness", test))] env: &crate::hooks::ScenarioInputs,
    #[cfg(any(feature = "control-harness", test))]
    control_launch: super::control_host::ControlLaunch,
    #[cfg(any(feature = "drawing-harness", test))] rail_launch: crate::toolrail::ToolRailLaunch,
) {
    #[cfg(any(feature = "scenario-harness", test))]
    let lookup = |name: &str| env.var(name);
    #[cfg(any(feature = "scenario-harness", test))]
    let scenario = quantick_ui_model::launch_scenario::Scenario(&lookup);
    #[cfg(any(feature = "control-harness", test))]
    {
        let owners = desk.workspace_calls().bound();
        (owners.control).apply_launch(control_launch, &mut owners.surfaces.access_panel);
    }
    #[cfg(any(feature = "drawing-harness", test))]
    {
        let owners = desk.workspace_calls().bound();
        if owners
            .surfaces
            .toolrail
            .apply_launch(rail_launch)
            .favorites_staged
        {
            owners
                .runtime
                .workspace
                .files
                .session_mut()
                .stage_favorites();
        }
    }
    #[cfg(any(feature = "scenario-harness", test))]
    scenario.history(&mut desk.workspace_calls().bound().runtime.history);
    // Captured drawing scenarios apply here rather than on the first
    // drawn frame: the demo appliers run earlier in that frame and ask
    // whether the inspector is open, so a hook another hook depends on has
    // to be in place before any of them. They live with the fields they
    // set — see `surfaces::drawing_chrome::apply_launch_hooks`.
    #[cfg(any(feature = "quick-range-harness", feature = "drawing-harness", test))]
    crate::surfaces::drawing_chrome::apply_launch_hooks(
        &mut desk.workspace_calls().bound().surfaces.drawing_chrome,
    );
    #[cfg(any(feature = "scenario-harness", test))]
    {
        let harness = &desk.workspace_calls().bound().chrome.harness;
        let (footprint, width) = (harness.footprint(), harness.candle_width());
        scenario.before_seed(&mut native::Desk(desk), footprint, width);
    }
    // Put the active layout on the first tab's panes before any autostart
    // hook: the file is what the user actually had open.
    desk.workspace_calls().bound().layout().ops().seed_new();
    #[cfg(any(feature = "scenario-harness", test))]
    {
        scenario.layout(&mut native::Desk(desk));
        let owners = desk.workspace_calls().bound();
        scenario.replay(
            &mut crate::surfaces::replay_browser::LaunchReplay(&mut owners.surfaces.replay_browser),
            &owners.runtime.active_tab().core.symbol,
        );
        scenario.after_replay(&mut native::Desk(desk));
    }
    // An env var is not a user edit: what the autostart hooks switched on
    // must not be written back as though the user had asked for it every
    // launch from now on. Same rule the indicator state follows.
    let runtime = desk.workspace_calls().bound().runtime;
    let staged_layers = runtime
        .active_tab()
        .flow_pane
        .layer_read()
        .mask(&runtime.style);
    runtime.workspace.files.layers_mut().record(staged_layers);
    #[cfg(any(feature = "scenario-harness", test))]
    scenario.toast(&mut native::Desk(desk));
}
