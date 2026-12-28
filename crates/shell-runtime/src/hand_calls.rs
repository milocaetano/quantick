//! Window, layer, mark and replay acts as the trader's hand: the call
//! that is made for an act when there is one, the owner when there is not.
//!
//! Contract: an act by hand that has an exact call reaches the window through
//! [`Hand::invoke`], which runs it through the registry as `Human`, so a click
//! and an agent's call journal the same row. A caller silent on a refusal
//! drops the answer; one that tells the trader uses [`toast_refusal`].
//! Owner: `quantick-shell-runtime`.

use quantick_control::error::ControlError;
use quantick_control_handlers::OpenTabs;
use quantick_control_handlers::attention;
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::market_palette::{self, MarketPalette};
use quantick_control_handlers::market_tab::MarketTabHost;
use quantick_control_handlers::market_windows::NativeWindowHost;
use quantick_control_handlers::notify::{self, Notify};
use quantick_control_handlers::strategy_desk::{self, StrategyDeskHost};
use quantick_control_handlers::window_surface;
use quantick_control_handlers::workspace::WorkspaceScopeTab;
use quantick_control_handlers::workspace_book::Workspaces;
use quantick_control_wire::appearance::APPEARANCE_CAPABILITY_ID;
use quantick_control_wire::command::Invoke;
use quantick_control_wire::drawing_magnet::{DrawingMagnetInput, RAIL_MAGNET_COMMAND};
use quantick_control_wire::layers::layer_call;
use quantick_control_wire::widget::{WIDGET_CLOSE_COMMAND, WidgetInput};
use quantick_control_wire::workspace::fold_context;
use quantick_layers::ChartLayer;
use quantick_session::window_act::WindowAct;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::lock_inputs_form::LockInputsForm;
use quantick_workspace::market_list::PaletteIntent;

use crate::lock_inputs::LockForms;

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
/// owner for a roll, which no call expresses. Answers the toast that closes it.
///
/// # Errors
/// The refusal the palette shows under its field.
pub fn market_palette<H>(host: &mut H, intent: PaletteIntent) -> Result<Option<String>, ModelError>
where
    H: Hand + MarketTabHost + NativeWindowHost + Lend<MarketPalette> + Lend<Workspaces> + ?Sized,
{
    let run = &mut |host: &mut H, call: Invoke| host.invoke(call);
    market_palette::settle(host, intent, run)
        .map_err(|refusal| ModelError::host(refusal.to_string()))
}

/// One window act, through its call.
///
/// # Errors
/// The call's own refusal.
pub fn window_act<H: Hand + ?Sized>(host: &mut H, act: WindowAct) -> Result<(), ControlError> {
    host.invoke(window_surface::by_hand(act)).map(drop)
}

/// Send what `form` holds when `apply` was pressed, and keep it for the next
/// frame while it is `open`.
pub fn settle_lock_inputs<H: Hand + Lend<LockForms> + ?Sized>(
    host: &mut H,
    mut form: LockInputsForm,
    open: bool,
    apply: bool,
) {
    if apply {
        let refused = host.invoke(form.call()).err();
        form.answered(refused.map(|refused| refused.message));
    }
    if open {
        *host.lend().open = Some(form);
    }
}

/// The mark hotkey's body: `attention.mark.create` on what is under the pointer.
pub fn take_mark<H: Hand + ?Sized>(host: &mut H, note: Option<String>) {
    match host.invoke(attention::by_hand(note)) {
        Ok(result) => tracing::info!(
            target: "quantick::control",
            event_code = "CONTROL_MARK_TAKEN",
            sequence = %result["sequence"],
            "mark taken"
        ),
        Err(error) => tracing::warn!(
            target: "quantick::control",
            event_code = "CONTROL_MARK_REFUSED",
            code = %error.code,
            "mark refused"
        ),
    }
}

/// A flip of the drawing rail's magnet; a refusal stays silent.
pub fn flip_rail_magnet<H: Hand + ?Sized>(host: &mut H, on: bool) {
    let input = DrawingMagnetInput { enabled: on };
    _ = host.invoke(Invoke::new(RAIL_MAGNET_COMMAND, &input));
}

/// A pane's close button; a refusal stays silent.
pub fn close_widget<H: Hand + ?Sized>(host: &mut H, id: &str) {
    let input = WidgetInput { id: id.to_owned() };
    _ = host.invoke(Invoke::new(WIDGET_CLOSE_COMMAND, &input));
}

/// Put the active tab's context charts away or bring them back, by how its
/// canvas stands: the call's refusal, and `None` when it ran or, with no
/// docked flow pane beside them, when there was nothing to ask.
pub fn toggle_context_charts<H>(host: &mut H) -> Option<ControlError>
where
    H: Hand + OpenTabs<Tab: WorkspaceScopeTab> + ?Sized,
{
    let tab = host.open_tab(host.active_tab_index())?;
    let collapse = tab.workspace_reading().context_toggle?;
    host.invoke(fold_context(collapse)).err()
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

/// One call a Settings row asked for, a refusal toasted. Answers the refusal's
/// words when the theme was refused: its menu stays open on them.
#[must_use]
pub fn settings_call<H: Hand + Lend<Notify> + ?Sized>(
    host: &mut H,
    call: Invoke,
) -> Option<String> {
    let theme = call.id == APPEARANCE_CAPABILITY_ID;
    let refused = host.invoke(call).err()?.message;
    notify::toast(host, refused.clone());
    theme.then_some(refused)
}

/// A host the Strategies tab and window run against: they read it, and send
/// the trader's commands as calls.
pub trait StrategyHand: Hand + Lend<Notify> + Lend<LockForms> + StrategyDeskHost {}
impl<H: Hand + Lend<Notify> + Lend<LockForms> + StrategyDeskHost + ?Sized> StrategyHand for H {}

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
