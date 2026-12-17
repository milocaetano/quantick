//! The drawing response crosses the gateway between two borrows of its owners.
use super::{DrawingAccess, DrawingEffects, apply_effects};
use crate::app::{GatewayPort, TabsPort};
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use quantick_chart_interaction::{pane::PaneSide, quick_range::PlaceRequest};
use quantick_control_handlers::annotate;
use quantick_ui_model::drawing_chrome::route::{self, DrawingHost, Parts};
use std::time::Instant;

/// The window's owners as the router's host.
struct Window<'a, A: ?Sized>(&'a mut A);

pub(crate) fn resolve_drawing_response<A: GatewayPort + TabsPort + ?Sized>(
    app: &mut A,
    ask: crate::surfaces::drawing_chrome::DrawingChromeAsk,
    now: Instant,
) {
    route::resolve(&mut Window(app), ask, now);
}

impl<A: GatewayPort + TabsPort + ?Sized> DrawingHost for Window<'_, A> {
    type Desk<'a>
        = DrawingAccess<'a>
    where
        Self: 'a;
    fn parts(&mut self) -> Parts<'_, DrawingAccess<'_>> {
        let owners = self.0.workspace_calls().bound();
        Parts {
            state: &mut owners.surfaces.drawing_chrome.model_state,
            presets: &mut owners.drawings.presets,
            desk: DrawingAccess::new(&mut owners.runtime.tabs),
            alerts: &mut *owners.audio.alerts,
        }
    }
    fn control_action(
        &mut self,
        capability: &str,
        version: u32,
        input: serde_json::Value,
    ) -> Result<(), quantick_control::error::ControlError> {
        let origin = quantick_control_handlers::local_invoke::ActionOrigin::Human;
        self.0
            .control_action(capability, version, origin, input)
            .map(drop)
    }
    fn quick_range_input(request: &PlaceRequest, side: PaneSide) -> Option<serde_json::Value> {
        annotate::quick_range_input(request, annotate::annotated_side(side))
    }
    fn open_alert_target(&mut self, selector: quantick_control_wire::alerts::DrawingSelector) {
        let wiring = self.0.workspace_calls().bound().into_wiring();
        crate::app::alerts_runtime::open_drawing_target(selector, wiring);
    }
    fn dismiss_quick_range(&mut self) {
        let owners = self.0.workspace_calls().bound();
        owners.surfaces.drawing_chrome.quick_range().dismiss();
    }
    fn sync_inline(&mut self) {
        let owners = self.0.workspace_calls().bound();
        DrawingAccess::new(&mut owners.runtime.tabs).sync_inline(&owners.surfaces.drawing_chrome);
    }
    #[cfg(any(feature = "drawing-harness", test))]
    fn place_text_note(&mut self) {
        let owners = self.0.workspace_calls().bound();
        let mut drawings = owners.drawings.with(&mut owners.surfaces.drawing_chrome);
        if drawings.place_text_note(&mut DrawingAccess::new(&mut owners.runtime.tabs)) {
            drawings.chrome.note_text_note_placed();
        }
    }
    fn settle(&mut self, effects: DrawingEffects) {
        crate::control::journal_own_magnet_flip(self.0, effects.own_magnet);
        let owners = self.0.workspace_calls().bound();
        if effects.inspector_moved {
            let files = &mut owners.runtime.workspace.files;
            files.session_mut().inspector_moved();
        }
        apply_effects(
            effects,
            &mut owners.surfaces.toast,
            &mut owners.surfaces.toolrail,
        );
    }
}
