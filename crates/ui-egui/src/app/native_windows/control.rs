//! Native geometry conversion and the control adapter over the retained workspace.
use super::{ArrangementHost, NativeWindows, QuantickApp, WindowId, present};
use eframe::egui;
use quantick_control::{error::ControlError, wire::WireU64};
use quantick_control_handlers::market_windows::*;
use quantick_control_wire::{
    native_window::{WindowInput, WindowState},
    scene::SceneSnapshot,
    workspace::{NativeObservation, PhysicalPlacement},
};

pub(super) fn observe(native: &mut NativeWindows, ctx: &egui::Context, window: WindowId) {
    let scale = ctx.pixels_per_point();
    let rect = |rect: egui::Rect| {
        let value = PhysicalPlacement {
            x_px: (rect.min.x * scale).round() as i32,
            y_px: (rect.min.y * scale).round() as i32,
            width_px: (rect.width() * scale).round() as u32,
            height_px: (rect.height() * scale).round() as u32,
        };
        (rect.is_finite() && rect.is_positive()).then_some(value)
    };
    ctx.input(|input| {
        let info = input.viewport();
        native.observed.insert(
            window,
            NativeObservation {
                source: "native_viewport".to_owned(),
                outer: info.outer_rect.and_then(rect),
                inner: info.inner_rect.and_then(rect),
                pixels_per_point: quantick_control::wire::canonical_f32(scale, 6),
                focused: info.focused,
                minimized: info.minimized,
                maximized: info.maximized,
            },
        );
    });
}

/// Which windows are minimised or focused while none paints; the rest of an
/// observation stays as last painted.
pub(super) fn observe_hidden(native: &mut NativeWindows, ctx: &egui::Context) {
    ctx.input(|input| {
        for (window, seen) in &mut native.observed {
            if let Some(info) = input.raw.viewports.get(&super::viewport(*window)) {
                (seen.focused, seen.minimized) = (info.focused, info.minimized);
            }
        }
    });
}

impl NativeWindowHost for QuantickApp {
    fn pin_capture_window(&self, requested: Option<WireU64>) -> Result<WireU64, ControlError> {
        target_window(self.runtime.tabs.windows(), requested).map(|window| WireU64::new(window.0))
    }
    fn present_capture_window(&mut self, window: WireU64) -> Result<WireU64, ControlError> {
        let window = target_window(self.runtime.tabs.windows(), Some(window))?;
        let previous = self.runtime.tabs.windows().presented();
        present(self, window);
        Ok(WireU64::new(previous.0))
    }
    fn capture_scene(&self) -> Option<&SceneSnapshot> {
        self.presentation.native.capture_scene.as_ref()
    }
    fn set_capture_scene(&mut self, scene: Option<SceneSnapshot>) {
        self.presentation.native.capture_scene = scene;
    }

    fn request_native_window(&mut self, state: WindowState) -> Result<(), ControlError> {
        self.chrome.title_bar.requests.request(state)
    }
    fn request_targeted_native_window(
        &mut self,
        input: WindowInput,
    ) -> Result<WireU64, ControlError> {
        request_targeted_native_window(self, input)
    }
    fn market_windows(&self) -> WindowsSnapshot {
        snapshot(&self.runtime.tabs, &self.presentation.native)
    }
    fn place_native_window(
        &mut self,
        input: PlacementInput,
    ) -> Result<PlacementResult, ControlError> {
        place(&mut self.presentation.native, &self.runtime.tabs, input)
    }
    fn operate_market_tabs(
        &mut self,
        operation: TabOperation,
    ) -> Result<TabOperationResult, ControlError> {
        operate_market_tabs(self, operation)
    }
}

fn request_targeted_native_window(
    app: &mut QuantickApp,
    input: WindowInput,
) -> Result<WireU64, ControlError> {
    let window = target_window(app.runtime.tabs.windows(), input.window_id)?;
    let focused = app.runtime.tabs.windows().focused();
    present(app, window);
    let outcome = app.chrome.title_bar.requests.request(input.state);
    present(app, focused);
    outcome?;
    Ok(WireU64::new(window.0))
}
fn snapshot(tabs: &ArrangementHost, native: &NativeWindows) -> WindowsSnapshot {
    windows_snapshot(tabs.windows(), &native.gesture, &native.observed)
}
fn place(
    native: &mut NativeWindows,
    tabs: &ArrangementHost,
    input: PlacementInput,
) -> Result<PlacementResult, ControlError> {
    admit_placement(&mut native.placements, tabs.windows(), input)
}
fn operate_market_tabs(
    app: &mut QuantickApp,
    operation: TabOperation,
) -> Result<TabOperationResult, ControlError> {
    let gesture = &mut app.presentation.native.gesture;
    let (result, selected) = operate_tabs(&mut app.runtime.tabs, gesture, operation)?;
    let focused = app.runtime.tabs.windows().focused();
    if let Some(window) = selected {
        present(app, window);
        app.chrome.title_bar.surface.show_market();
    }
    present(app, focused);
    Ok(result)
}
