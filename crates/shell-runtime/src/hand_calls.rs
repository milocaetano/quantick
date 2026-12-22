//! Window, canvas, layer, mark and replay acts as the trader's hand: the call
//! that is made for an act when there is one, the owner when there is not.
//!
//! Contract: a surface sends one act through one of these functions; the
//! window runs a call through its registry as `Human`, so a click and an
//! agent's call journal the same row.
//! Owner: `quantick-shell-runtime`.

use crate::ui_commands::UiCommandHost;
use quantick_control::error::ControlError;
use quantick_control::wire::WireU64;
use quantick_control_handlers::TabDirectory;
use quantick_control_handlers::attention;
use quantick_control_handlers::canvas::{self, Canvas};
use quantick_control_handlers::deal_recording;
use quantick_control_handlers::desk::{self, Desk};
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::market_palette::{self, MarketPalette};
use quantick_control_handlers::market_tab::MarketTabHost;
use quantick_control_handlers::notify::{self, Notify};
use quantick_control_handlers::replay;
use quantick_control_handlers::strategy_desk::{self, StrategyDeskHost};
use quantick_control_handlers::window_act::Surfaces;
use quantick_control_handlers::window_surface;
use quantick_control_handlers::workspace_book::Workspaces;
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::layers::{SET_VISIBILITY, SetVisibilityInput};
use quantick_control_wire::settings_sections::{DeskAct, SettingsAct};
use quantick_layers::ChartLayer;
use quantick_replay::clock::ReplayControl;
use quantick_replay::recorder::DealRecordingAction;
use quantick_session::window_act::WindowAct;
use quantick_ui_model::chrome_toolbar::Action as ToolbarAction;
use quantick_ui_model::error::ModelError;
use quantick_workspace::canvas::CanvasCommand;
use quantick_workspace::market_list::PaletteIntent;

/// What a call answers.
pub type HandResult = Result<serde_json::Value, ControlError>;

/// A window that runs a named call as the trader's hand.
pub trait Hand {
    /// # Errors
    /// The call's own refusal.
    fn invoke(&mut self, id: &str, version: u32, input: serde_json::Value) -> HandResult;
}

/// Run `call` on `host` as the trader's hand.
///
/// # Errors
/// The call's own refusal.
pub fn run(host: &mut (impl Hand + ?Sized), call: Invoke) -> Result<(), ControlError> {
    host.invoke(call.id, call.version, call.input).map(drop)
}

/// `market.palette.open` with an empty field, as `+`, `Ctrl+T` and Home's
/// Open a market show the palette.
///
/// # Errors
/// The call's own refusal.
pub fn show_palette<H: Hand + ?Sized>(host: &mut H) -> Result<(), ControlError> {
    run(
        host,
        quantick_control_wire::market_palette::show_palette(false),
    )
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
    let run = &mut |host: &mut H, call: Invoke| host.invoke(call.id, call.version, call.input);
    market_palette::settle(host, intent, run)
        .map_err(|refusal| ModelError::host(refusal.to_string()))
}

/// The mark hotkey: `attention.mark.create` on what is under the pointer.
///
/// # Errors
/// The call's own refusal.
pub fn mark(host: &mut (impl Hand + ?Sized), note: Option<String>) -> HandResult {
    let call = attention::by_hand(note);
    host.invoke(call.id, call.version, call.input)
}

/// One replay transport bar control, as `replay.transport.set` on the
/// active tab.
///
/// # Errors
/// The call's own refusal.
pub fn replay_control(
    host: &mut (impl Hand + ?Sized),
    control: ReplayControl,
) -> Result<(), ControlError> {
    run(host, replay::by_hand(control))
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
    at: (u64, u64),
    layer: ChartLayer,
    visible: bool,
) -> Result<(), ControlError> {
    run(host, layer_call(at, layer, visible))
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

/// Run each of `calls` as the trader's hand, a refusal toasted.
pub fn run_all<H: Hand + Lend<Notify> + ?Sized>(host: &mut H, calls: Vec<Invoke>) {
    for call in calls {
        if let Err(refused) = run(host, call) {
            notify::toast(host, refused.message);
        }
    }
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
        Ok(call) => run(host, call),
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
        Ok(call) => run(host, call),
        Err(act) => desk::settle_row(host, act).map(drop),
    }
}

/// One REC act on `tab`, its refusal toasted; `false` when no call carries it,
/// for the caller to hand to the tab's recorder.
pub fn deal_recording<H: Hand + Lend<Notify> + TabDirectory + ?Sized>(
    host: &mut H,
    action: DealRecordingAction,
) -> bool {
    let tab = host.tab_id_at(host.active_tab_index());
    let Ok(call) = deal_recording::by_hand(tab, action) else {
        return false;
    };
    if let Err(refused) = run(host, call) {
        notify::toast(host, refused.message);
    }
    true
}

/// A host the Strategies tab and window run against: they read it, and send
/// the trader's commands as calls.
pub trait StrategyHand: Hand + Lend<Notify> + StrategyDeskHost + UiCommandHost {}
impl<H: Hand + Lend<Notify> + StrategyDeskHost + UiCommandHost + ?Sized> StrategyHand for H {}

/// One command from the Strategies tab or window, sent as the trader's hand:
/// its call when one is made, else the desk's own send. What the trader must
/// read, a refusal or the library file a save wrote, reaches the toast.
pub fn strategy_desk<H: StrategyHand + ?Sized>(
    host: &mut H,
    sent: quantick_session::strategy_desk::DeskSent,
) {
    match strategy_desk::by_hand(sent) {
        Ok(call) => {
            let answer = host.invoke(call.id, call.version, call.input);
            let saved = answer.map(|value| value["saved_as"].as_str().map(str::to_owned));
            if let Some(text) = strategy_desk::hand_toast(saved) {
                notify::toast(host, text);
            }
        }
        Err(sent) => strategy_desk::send_by_hand(host, sent),
    }
}

/// A toolbar button's call or window act; whether the button was one.
pub fn toolbar<H: Hand + Lend<Surfaces> + ?Sized>(host: &mut H, action: ToolbarAction) -> bool {
    if let Some(call) = action.invoke() {
        _ = run(host, call);
        return true;
    }
    (action.window_act())
        .map(|act| _ = window_act(host, act))
        .is_some()
}
