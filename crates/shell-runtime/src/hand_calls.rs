//! Window, canvas and layer acts as the trader's hand: the call that is made
//! for an act when there is one, the owner when there is not.
//!
//! Contract: a surface sends one act through one of these functions; the
//! window runs a call through its registry as `Human`, so a click and an
//! agent's call journal the same row.
//! Owner: `quantick-shell-runtime`.

use crate::ui_commands::{UiCommandHost, execute};
use quantick_control::error::ControlError;
use quantick_control::wire::WireU64;
use quantick_control_handlers::canvas::{self, Canvas};
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::window_act::Surfaces;
use quantick_control_handlers::window_surface;
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::layers::{SET_VISIBILITY, SetVisibilityInput};
use quantick_layers::ChartLayer;
use quantick_session::window_act::WindowAct;
use quantick_ui_model::chrome_toolbar::Action as ToolbarAction;
use quantick_workspace::canvas::CanvasCommand;

/// What a call answers.
pub type HandResult = Result<serde_json::Value, ControlError>;

/// A window that runs a named call as the trader's hand.
pub trait Hand {
    /// # Errors
    /// The call's own refusal.
    fn invoke(&mut self, id: &str, version: u32, input: serde_json::Value) -> HandResult;
}

/// Run `call` on `host` as the trader's hand.
fn run(host: &mut (impl Hand + ?Sized), call: Invoke) -> Result<(), ControlError> {
    host.invoke(call.id, call.version, call.input).map(drop)
}

/// One window act: its call when one is made, else the surfaces' owner.
///
/// # Errors
/// The call's own refusal.
pub fn window_act<H: Hand + Lend<Surfaces> + ?Sized>(
    host: &mut H,
    act: WindowAct,
) -> Result<(), ControlError> {
    match window_surface::by_hand(act) {
        Ok(call) => run(host, call),
        Err(act) => {
            host.lend().act(act);
            Ok(())
        }
    }
}

/// One canvas command: its call when one is made, else the canvas's owner.
///
/// # Errors
/// The call's or the canvas's own refusal.
pub fn canvas_command<H: Hand + Lend<Canvas> + ?Sized>(
    host: &mut H,
    command: CanvasCommand,
) -> Result<(), ControlError> {
    match canvas::by_hand(command) {
        Ok(call) => run(host, call),
        Err(command) => canvas::act_on_canvas(host, command).map(drop),
    }
}

/// Switch `layer` of pane `pane_id` on tab `tab_id` to `visible` through
/// `layers.visibility.set`, as the menu bar's layer rows and shortcuts do.
///
/// # Errors
/// The call's own refusal.
pub fn set_layer(
    host: &mut (impl Hand + ?Sized),
    (tab_id, pane_id): (u64, u64),
    layer: ChartLayer,
    visible: bool,
) -> Result<(), ControlError> {
    let input = SetVisibilityInput {
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
        layer_id: layer.id().to_owned(),
        visible,
    };
    run(host, Invoke::new(CommandId::new(SET_VISIBILITY.id), &input))
}

/// A toolbar button's UI command, call or window act; whether the button was one.
pub fn toolbar<H: Hand + Lend<Surfaces> + UiCommandHost + ?Sized>(
    host: &mut H,
    action: ToolbarAction,
) -> bool {
    if let Some(command) = action.ui_command() {
        _ = execute(host, command);
        return true;
    }
    if let Some(call) = action.invoke() {
        _ = run(host, call);
        return true;
    }
    (action.window_act())
        .map(|act| _ = window_act(host, act))
        .is_some()
}
