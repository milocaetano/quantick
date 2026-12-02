//! Native presentation requests through a headless host port.
use crate::call::{answer, parse};
use crate::market_windows::NativeWindowHost;
use crate::wire::native_window::{WINDOW_STATE, WindowInput, WindowResult};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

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
    let input: WindowInput = parse(value)?;
    let window_id = app.request_targeted_native_window(input)?;
    answer(&WindowResult {
        requested: input.state,
        window_id: Some(window_id),
    })
}
