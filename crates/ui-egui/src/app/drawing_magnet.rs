//! The drawing rail's OHLC magnet, shared by the rail button and automation,
//! and each drawing's own, shared by its context bar and automation: the
//! hand's two paths onto the calls `quantick_control_handlers::drawing_magnet`
//! docks.

pub(crate) use quantick_control_wire::drawing_magnet::*;

use crate::app::{GatewayPort, TabsPort};
use quantick_control::wire::WireU64;
use quantick_drawings::DrawingId;
use quantick_shell_runtime::ui_commands::commands;
use quantick_ui_model::command::{UiCommand, UiCommandPort as _};

/// A hand's flip of the rail's magnet is `annotate.magnet.set`, so it
/// journals alike. Without control access it lands directly.
pub(crate) fn flip_rail_magnet<P: GatewayPort + ?Sized>(app: &mut P, on: bool) {
    let input = serde_json::json!({ "enabled": on });
    let human = quantick_control_wire::local_invoke::ActionOrigin::Human;
    if app
        .control_action(DRAWING_MAGNET_CAPABILITY_ID, 1, human, input)
        .is_err()
    {
        let set = UiCommand::Window(quantick_session::window_act::WindowAct::SetRailMagnet(on));
        _ = commands(app.as_window()).send(set);
    }
}

/// Journal a hand's flip of the selection's own magnet as the call's event,
/// by the trader's hand; the flip itself landed with the context bar's
/// edited copy, so it never enters the control trace a replay re-runs.
/// Without control access there is no journal.
pub(crate) fn journal_own_magnet_flip<P>(app: &mut P, flip: Option<(DrawingId, bool)>)
where
    P: GatewayPort + TabsPort + ?Sized,
{
    let Some((id, enabled)) = flip else {
        return;
    };
    let reads = app.tab_reads();
    let tab_index = reads.active_tab_index();
    let tabs = reads.tabs();
    let pane = tabs[tab_index].pane(tabs[tab_index].drawing_side());
    let input = ObjectMagnetInput {
        tab_id: WireU64::new(tabs.id_at(tab_index)),
        pane_id: WireU64::new(pane.id),
        drawing_id: WireU64::new(id.0),
        enabled,
    };
    if let Some(access) = app.gateway_slot().as_mut()
        && let Some(actor) = access.hand_actor()
    {
        access.append_event(input.hand_event(&actor));
    }
}
