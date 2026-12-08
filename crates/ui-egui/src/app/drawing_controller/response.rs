//! The drawing response crosses the gateway between two borrows of its owners.
use super::{DrawingAccess, QUICK_RANGE_REFUSED};
use crate::app::{GatewayPort, TabsPort};
use crate::surfaces::toast;
use quantick_chart_interaction::quick_range::conversion_plan::PlacementOutcome;
use std::time::Instant;

/// The registered capability runs synchronously before the remaining drawing
/// response. Invalid input still leaves those ordinary commands to execute.
pub(crate) fn resolve_drawing_response<A: GatewayPort + TabsPort + ?Sized>(
    app: &mut A,
    mut ask: crate::surfaces::drawing_chrome::DrawingChromeAsk,
    now: Instant,
) {
    crate::app::alerts_runtime::open_drawing_target(&mut ask, || {
        app.workspace_calls().bound().into_wiring()
    });
    let owners = app.workspace_calls().bound();
    let mut drawings = owners.drawings.with(&mut owners.surfaces.drawing_chrome);
    if let Some(action) = drawings.begin_registered_action(&mut ask) {
        let pending = action.pending;
        let result = app.control_action(
            action.capability,
            action.version,
            crate::control::ActionOrigin::Human,
            action.input,
        );
        let outcome = PlacementOutcome::of(result.is_ok());
        let owners = app.workspace_calls().bound();
        let mut drawings = owners.drawings.with(&mut owners.surfaces.drawing_chrome);
        let explain = drawings.finish_registered_action(pending, outcome);
        if let Err(error) = result {
            tracing::warn!(target:"quantick::control",event_code="QUICK_RANGE_ACTION_REFUSED",action=action.action_id,code=%error.code,error=%error.message,"the quick-range drawing could not be placed");
            if explain {
                toast::note(
                    &mut app.workspace_calls().bound().surfaces.toast,
                    QUICK_RANGE_REFUSED,
                    now,
                );
            }
        }
    }
    let owners = app.workspace_calls().bound();
    let mut drawings = owners.drawings.with(&mut owners.surfaces.drawing_chrome);
    let effects = drawings.apply_drawing_chrome(
        ask,
        &mut DrawingAccess::new(&mut owners.runtime.tabs),
        &mut *owners.audio.alerts,
        now,
    );
    crate::control::journal_own_magnet_flip(app, effects.own_magnet);
    let owners = app.workspace_calls().bound();
    if effects.inspector_moved {
        owners
            .runtime
            .workspace
            .files
            .session_mut()
            .inspector_moved();
    }
    effects.apply(&mut owners.surfaces.toast, &mut owners.surfaces.toolrail);
}
