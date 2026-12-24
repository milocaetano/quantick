//! The layout strip and the delete confirmation it opens, painted: what a
//! click on either asks for is applied by the layout adapter.

use super::LayoutAdapter;
use crate::app::{GatewayPort as _, QuantickApp};
use crate::pane::PaneSide;
use eframe::egui;
use quantick_control_handlers::layout::OPEN_STRIP_CAPABILITY_ID;
use quantick_ui_model::layout_dialogs::{Effects, Intent, StripAction, StripFrame, strip_rect};
use quantick_ui_model::layout_ops::delete_prompt;
use quantick_ui_model::layout_strip::{StripModel, dialog_requests};

/// Draw every docked chart's layout label or open strip and apply their addressed
/// actions after the shared catalogue borrow is released, the calls among
/// them as the trader's hand.
pub(in crate::app) fn draw_layout_strips(window: &mut QuantickApp, ui: &mut eframe::egui::Ui) {
    let app = &mut window.layout_adapter();
    let (actions, effects) = pane_strip_actions(app, ui);
    let calls = app.settle_strips(effects, actions);
    quantick_shell_runtime::hand_calls::run_all(window.as_window(), calls);
}

/// The confirmation a delete waits on: the layout's name, what goes with
/// it, and the two buttons. Enter and Escape both cancel — both
/// consumed here, so neither reaches the chart's own key handling —
/// and nothing else on the window is touched while it is up.
pub(in crate::app) fn draw_layout_delete_confirm(
    app: &mut LayoutAdapter<'_>,
    ctx: &eframe::egui::Context,
) {
    let Some(id) = app.chrome.dialogs.model_state.pending_delete() else {
        return;
    };
    let Some(prompt) = delete_prompt(app, id) else {
        return app.answer_layout_delete(false);
    };
    let answer = (app.chrome.dialogs)
        .with_pass(
            quantick_ui_model::Slot::Overlay,
            |_| {},
            |view, _| view.confirm(ctx, &prompt),
        )
        .flatten();
    if let Some(yes) = answer {
        app.answer_layout_delete(yes);
    }
}

/// One frame of the shared catalogue, composed into each visible pane.
fn pane_strip_actions(
    app: &mut LayoutAdapter<'_>,
    ui: &eframe::egui::Ui,
) -> (Vec<(u64, PaneSide, StripAction)>, Vec<Effects>) {
    let (ctx, tab_id) = (ui.ctx().clone(), app.tabs.active_id());
    let tab = &app.tabs[app.active];
    let docked = tab.panes().filter_map(|(pane, side)| {
        // A chart that floats has no strip, and its info line no label to clear.
        crate::layout_strip::note_label(&ctx, (tab_id, side), 0.0);
        let chart = pane.frame.chart_rect.filter(|_| pane.frame.docked)?;
        Some((side, pane.id, strip_rect(chart)))
    });
    let strips = app.reads().strips(docked);
    let palettes = Vec::from_iter(strips.iter().map(|s| tab.pane(s.at.1).palette(&ctx)));
    let (dialogs, book) = (&mut app.chrome.dialogs, app.store.book());
    let frames = tab.panes().map(|(pane, _)| &pane.frame);
    let axes = frames.flat_map(|f| [f.price_gutter, f.time_strip, f.lane_time_strip]);
    let menu = egui::Popup::is_any_open(&ctx);
    let frame = ctx.input(|input| StripFrame {
        now: input.time,
        strips: strips.iter().map(|s| (s.at, s.rect, s.active)).collect(),
        axes: axes.flatten().collect(),
        pointer: input.pointer.latest_pos().map(Into::into),
        press: input.pointer.press_origin().map(Into::into),
        held: input.pointer.any_down(),
        menu,
    });
    dialogs.update(Intent::StripFrame(frame));
    let menus = &mut app.tabs.runtime_mut(app.active).ui.menus;
    let (mut addressed, mut requests) = (Vec::new(), Vec::new());
    for (strip, palette) in strips.into_iter().zip(&palettes) {
        let open = dialogs.model_state.strip_open(strip.at);
        let name = (book.get(strip.active)).map_or("", |layout| layout.name.as_str());
        let (actions, rect) = dialogs.with_updates(
            |response| requests.extend(dialog_requests(response.model_effects)),
            |_, session| {
                let model = StripModel::of(book, session.state(), &strip);
                crate::layout_strip::draw_foot(ui, (&strip, name, open), palette, model, session)
            },
        );
        let actions = dialogs.model_state.take_strip(actions);
        let id = format!("layout_strip.{}", strip.pane);
        menus.publish(id, name, rect, Some(OPEN_STRIP_CAPABILITY_ID));
        if let Some(row) = menus.drawn.last_mut() {
            row.selected = open;
        }
        addressed.extend((actions.into_iter()).map(|action| (strip.at.0, strip.at.1, action)));
    }
    (addressed, requests)
}
