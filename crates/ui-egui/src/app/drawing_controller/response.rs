//! The drawing response crosses the gateway between two borrows of the app.
use super::{DrawingAccess, DrawingEffects, apply_effects};
use crate::app::{GatewayPort as _, QuantickApp};
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use quantick_control_wire::command::Invoke;
use quantick_ui_model::drawing_chrome::route::{self, DrawingHost, Parts};
use std::time::Instant;

/// The app as the router's host.
struct Window<'a>(&'a mut QuantickApp);

pub(crate) fn resolve_drawing_response(
    app: &mut QuantickApp,
    ask: crate::surfaces::drawing_chrome::DrawingChromeAsk,
    now: Instant,
) {
    route::resolve(&mut Window(app), ask, now);
}

impl DrawingHost for Window<'_> {
    type Desk<'a>
        = DrawingAccess<'a>
    where
        Self: 'a;
    fn parts(&mut self) -> Parts<'_, DrawingAccess<'_>> {
        let app = &mut *self.0;
        Parts {
            state: &mut app.surfaces.drawing_chrome.model_state,
            presets: &mut app.drawings.presets,
            desk: DrawingAccess::new(&mut app.runtime.tabs),
            alerts: &mut *app.audio.alerts,
        }
    }
    fn invoke(&mut self, call: Invoke) -> Result<(), quantick_control::error::ControlError> {
        quantick_shell_runtime::hand_calls::Hand::invoke(self.0.as_window(), call).map(drop)
    }
    fn open_alert_target(&mut self, selector: quantick_control_wire::alerts::DrawingSelector) {
        let wiring = self.0.indicator_wiring();
        crate::app::alerts_runtime::open_drawing_target(selector, wiring);
    }
    fn dismiss_quick_range(&mut self) {
        self.0.surfaces.drawing_chrome.quick_range().dismiss();
    }
    fn sync_inline(&mut self) {
        let app = &mut *self.0;
        DrawingAccess::new(&mut app.runtime.tabs).sync_inline(&mut app.surfaces.drawing_chrome);
    }
    #[cfg(any(feature = "harness", test))]
    fn place_text_note(&mut self) {
        let app = &mut *self.0;
        let mut drawings = app.drawings.with(&mut app.surfaces.drawing_chrome);
        if drawings.place_text_note(&mut DrawingAccess::new(&mut app.runtime.tabs)) {
            drawings.chrome.edit().note_text_note_placed();
        }
    }
    fn settle(&mut self, effects: DrawingEffects) {
        let flip = effects.own_magnet;
        crate::app::control_host::lend_gateway(self.0.as_window(), |gate, desk| {
            gate.journal_own_magnet_flip(desk.as_window(), flip)
        });
        let app = &mut *self.0;
        if effects.inspector_moved {
            let files = &mut app.runtime.workspace.files;
            files.session_mut().inspector_moved();
        }
        apply_effects(effects, &mut app.surfaces.toast, &mut app.surfaces.toolrail);
    }
}
