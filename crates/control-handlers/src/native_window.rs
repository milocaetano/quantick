//! Native presentation requests through a headless host port.
use crate::call::{answer, parse};
use crate::wire::native_window::{WINDOW_STATE, WindowInput, WindowResult, WindowState};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

pub trait NativeWindowHost {
    /// Resolve once before a read can park; later focus changes cannot retarget it.
    fn pin_capture_window(
        &self,
        requested: Option<quantick_control::wire::WireU64>,
    ) -> Result<quantick_control::wire::WireU64, ControlError> {
        let id = requested.unwrap_or(quantick_control::wire::WireU64::new(0));
        if id.get() != 0 {
            return Err(ControlError::invalid_request(
                "market_window.missing_window",
            ));
        }
        Ok(id)
    }
    /// Switch only the read presentation, returning the previous presentation.
    fn present_capture_window(
        &mut self,
        window: quantick_control::wire::WireU64,
    ) -> Result<quantick_control::wire::WireU64, ControlError> {
        self.pin_capture_window(Some(window))
    }
    fn capture_scene(&self) -> Option<&crate::wire::scene::SceneSnapshot> {
        None
    }
    fn set_capture_scene(&mut self, _: Option<crate::wire::scene::SceneSnapshot>) {}

    fn request_targeted_native_window(
        &mut self,
        input: WindowInput,
    ) -> Result<quantick_control::wire::WireU64, ControlError> {
        if input.window_id.is_some_and(|id| id.get() != 0) {
            return Err(ControlError::invalid_request(
                "market_window.missing_window",
            ));
        }
        self.request_native_window(input.state)?;
        Ok(quantick_control::wire::WireU64::new(0))
    }
    fn market_windows(&self) -> crate::wire::market_windows::WindowsSnapshot {
        crate::wire::market_windows::WindowsSnapshot::default()
    }
    fn operate_market_tabs(
        &mut self,
        _: crate::wire::market_windows::TabOperation,
    ) -> Result<crate::wire::market_windows::TabOperationResult, ControlError> {
        Err(ControlError::invalid_request(
            "market windows are unavailable",
        ))
    }
    fn place_native_window(
        &mut self,
        _: crate::wire::market_windows::PlacementInput,
    ) -> Result<crate::wire::market_windows::PlacementResult, ControlError> {
        Err(ControlError::invalid_request(
            "native window placement is unavailable",
        ))
    }
    fn request_native_window(&mut self, _: WindowState) -> Result<(), ControlError> {
        Err(ControlError::invalid_request(
            "native window is unavailable",
        ))
    }
}

pub fn register<H: NativeWindowHost + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register_outside_replay(
        spec_descriptor::<WindowInput, WindowResult>(&WINDOW_STATE),
        set,
    )
}

fn set<H: NativeWindowHost + ?Sized, A>(
    app: &mut H,
    _: &mut A,
    _: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let input: WindowInput = parse(&value)?;
    let window_id = app.request_targeted_native_window(input)?;
    answer(&WindowResult {
        requested: input.state,
        window_id: Some(window_id),
    })
}
