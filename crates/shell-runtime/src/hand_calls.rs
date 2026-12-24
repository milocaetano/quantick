//! Window, canvas, layer, mark and replay acts as the trader's hand: the call
//! that is made for an act when there is one, the owner when there is not.
//!
//! Contract: an act by hand that has an exact call reaches the window through
//! [`Hand::invoke`], which runs it through the registry as `Human`, so a click
//! and an agent's call journal the same row. A caller silent on a refusal
//! drops the answer; one that tells the trader uses [`toast_refusal`].
//! Owner: `quantick-shell-runtime`.

use quantick_control::error::ControlError;
use quantick_control::wire::WireU64;
use quantick_control_handlers::canvas::{self, Canvas};
use quantick_control_handlers::desk::{self, Desk};
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::market_palette::{self, MarketPalette};
use quantick_control_handlers::market_tab::MarketTabHost;
use quantick_control_handlers::notify::{self, Notify};
use quantick_control_handlers::strategy_desk::{self, StrategyDeskHost};
use quantick_control_handlers::window_act::Surfaces;
use quantick_control_handlers::window_surface;
use quantick_control_handlers::workspace_book::Workspaces;
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::layers::{SET_VISIBILITY, SetVisibilityInput};
use quantick_control_wire::settings_sections::{DeskAct, SettingsAct};
use quantick_layers::ChartLayer;
use quantick_session::window_act::WindowAct;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_ui_model::error::ModelError;
use quantick_workspace::canvas::CanvasCommand;
use quantick_workspace::market_list::PaletteIntent;

/// What a call answers.
pub type HandResult = Result<serde_json::Value, ControlError>;

/// A window that runs a named call as the trader's hand.
pub trait Hand {
    /// The one entry for an act by hand; the caller settles the answer.
    ///
    /// # Errors
    /// The call's own refusal.
    fn invoke(&mut self, call: Invoke) -> HandResult;
}

/// What an answer carries, or `None` once its refusal is on the toast.
pub fn toast_refusal<H: Lend<Notify> + ?Sized, T>(
    host: &mut H,
    answer: Result<T, ControlError>,
) -> Option<T> {
    answer
        .map_err(|refused| notify::toast(host, refused.message))
        .ok()
}

/// Run each of `calls` as the trader's hand, a refusal toasted.
pub fn run_all<H: Hand + Lend<Notify> + ?Sized>(
    host: &mut H,
    calls: impl IntoIterator<Item = Invoke>,
) {
    for call in calls {
        let answer = host.invoke(call);
        _ = toast_refusal(host, answer);
    }
}

/// Run `calls` as the trader's hand, each only once the one before it was
/// accepted: a refusal is toasted and ends the run.
pub fn run_until_refused<H: Hand + Lend<Notify> + ?Sized>(
    host: &mut H,
    calls: impl IntoIterator<Item = Invoke>,
) {
    _ = calls.into_iter().all(|call| {
        let answer = host.invoke(call);
        toast_refusal(host, answer).is_some()
    });
}

/// Carry out a workspace row with `carry_out`, then the calls an exit owes the
/// script panel, telling the exit how they went: it waits until told, so a save
/// already made, which leaves no call, is told too. A refusal is toasted, and
/// the exit stays and asks again.
pub fn workspace_row<H: Hand + Lend<Notify> + ?Sized>(
    host: &mut H,
    row: WorkspaceCommand,
    carry_out: impl Fn(&mut H, WorkspaceCommand) -> Option<Vec<Invoke>>,
) {
    let Some(owed) = carry_out(host, row) else {
        return;
    };
    let refused = owed.into_iter().find_map(|call| host.invoke(call).err());
    let refusal = refused.map(|refused| refused.message);
    if let Some(reason) = &refusal {
        notify::toast(host, reason.clone());
    }
    carry_out(host, WorkspaceCommand::ScriptSaved(refusal));
}

/// What the market palette asked: its calls as the trader's hand, or the
/// owners for an act no call expresses. Answers the toast that closes it.
///
/// # Errors
/// The refusal the palette shows under its field.
pub fn market_palette<H: Hand + MarketTabHost + Lend<MarketPalette> + Lend<Workspaces> + ?Sized>(
    host: &mut H,
    intent: PaletteIntent,
) -> Result<Option<String>, ModelError> {
    let run = &mut |host: &mut H, call: Invoke| host.invoke(call);
    market_palette::settle(host, intent, run)
        .map_err(|refusal| ModelError::host(refusal.to_string()))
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
        Ok(call) => host.invoke(call).map(drop),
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
        Ok(call) => host.invoke(call).map(drop),
        Err(command) => canvas::act_on_canvas(host, command).map(drop),
    }
}

/// The `layers.visibility.set` call that switches `layer` of pane `pane_id` on
/// tab `tab_id` to `visible`, for a caller that runs it later.
#[must_use]
pub fn layer_call((tab_id, pane_id): (u64, u64), layer: ChartLayer, visible: bool) -> Invoke {
    let input = SetVisibilityInput {
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
        layer_id: layer.id().to_owned(),
        visible,
    };
    Invoke::new(CommandId::new(SET_VISIBILITY.id), &input)
}

/// The calls for the layer rows a pane's menu chose, drained from `choices`.
pub fn layer_calls(
    at: (u64, u64),
    choices: &mut Vec<(ChartLayer, bool)>,
) -> impl Iterator<Item = Invoke> + '_ {
    choices
        .drain(..)
        .map(move |(layer, on)| layer_call(at, layer, on))
}

/// One desk act: its call when one is made, else the desk's owner.
///
/// # Errors
/// The call's or the owner's own refusal.
pub fn desk_act<H: Hand + Lend<Desk> + ?Sized>(
    host: &mut H,
    act: DeskAct,
) -> Result<(), ControlError> {
    match desk::by_hand(act) {
        Ok(call) => host.invoke(call).map(drop),
        Err(act) => desk::desk_act(host, act).map(drop),
    }
}

/// One Settings window row: its call when one is made, else the desk's owner.
///
/// # Errors
/// The call's or the owner's own refusal.
pub fn settings_row<H: Hand + Lend<Desk> + ?Sized>(
    host: &mut H,
    act: SettingsAct,
) -> Result<(), ControlError> {
    match desk::row_by_hand(act) {
        Ok(call) => host.invoke(call).map(drop),
        Err(act) => desk::settle_row(host, act).map(drop),
    }
}

/// A host the Strategies tab and window run against: they read it, and send
/// the trader's commands as calls.
pub trait StrategyHand: Hand + Lend<Notify> + StrategyDeskHost {}
impl<H: Hand + Lend<Notify> + StrategyDeskHost + ?Sized> StrategyHand for H {}

/// One command from the Strategies tab or window, sent as the trader's hand:
/// its call when one is made, else the desk's own send. What the trader must
/// read, a refusal or the library file a save wrote, reaches the toast.
pub fn strategy_desk<H: StrategyHand + ?Sized>(
    host: &mut H,
    sent: quantick_session::strategy_desk::DeskSent,
) {
    match strategy_desk::by_hand(sent) {
        Ok(call) => {
            let answer = host.invoke(call);
            let saved = answer.map(|value| value["saved_as"].as_str().map(str::to_owned));
            if let Some(text) = strategy_desk::hand_toast(saved) {
                notify::toast(host, text);
            }
        }
        Err(sent) => strategy_desk::send_by_hand(host, sent),
    }
}

#[cfg(test)]
#[path = "hand_calls_tests.rs"]
mod hand_calls_tests;
