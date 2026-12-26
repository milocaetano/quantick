//! The layout strip and the delete confirmation it opens, painted: what a
//! click on either asks for is applied by the layout adapter.

use super::LayoutAdapter;
use crate::app::{GatewayPort as _, QuantickApp};
use crate::pane::PaneSide;
use eframe::egui;
use quantick_control_handlers::layout::OPEN_STRIP_CAPABILITY_ID;
use quantick_ui_model::layout_dialogs::{Effects, Intent, StripAction, StripFrame, strip_rect};
use quantick_ui_model::layout_strip::{PaneStrip, StripModel, dialog_requests};

/// Draw every docked chart's layout button and open strip and apply their addressed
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
    let pending = app.chrome.dialogs.model_state.pending_delete();
    let Some(prompt) = pending.and_then(|id| app.layout_delete_prompt(id)) else {
        return;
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
    let ctx = ui.ctx().clone();
    let tab = &app.tabs[app.active];
    let docked = tab.panes().filter_map(|(pane, side)| {
        // A chart that floats has no strip and no button.
        let chart = pane.frame.chart_rect.filter(|_| pane.frame.docked)?;
        let strip = strip_rect(chart, pane.frame.time_strip);
        Some((side, pane.id, strip))
    });
    let strips = app.reads().strips(docked);
    let (dialogs, book) = (&mut app.chrome.dialogs, app.store.book());
    let named = |strip: PaneStrip| {
        let pane = tab.pane(strip.at.1);
        let name = (book.get(strip.active)).map_or("", |layout| layout.name.as_str());
        let words = pane.presentation.footprint.lod.words.as_ref();
        let warning = words.and_then(|words| words.warning.clone());
        let button = crate::layout_strip::button(&ctx, pane.frame.foot()?, name, warning.is_some());
        Some((strip, button, name, warning.unwrap_or_default()))
    };
    let feet = Vec::from_iter(strips.into_iter().filter_map(named));
    let frames = tab.panes().map(|(pane, _)| &pane.frame);
    let axes = frames.flat_map(|f| [f.price_gutter, f.time_strip, f.lane_time_strip]);
    let menu = egui::Popup::is_any_open(&ctx);
    let frame = ctx.input(|input| StripFrame {
        now: input.time,
        strips: feet
            .iter()
            .map(|(s, ..)| (s.at, s.rect, s.active))
            .collect(),
        buttons: feet.iter().map(|(s, b, ..)| (s.at, b.pressed())).collect(),
        axes: axes.flatten().collect(),
        pointer: input.pointer.latest_pos().map(Into::into),
        press: input.pointer.press_origin().map(Into::into),
        held: input.pointer.any_down(),
        pressed: input.pointer.any_pressed(),
        menu,
    });
    dialogs.update(Intent::StripFrame(frame));
    let tab = app.tabs.runtime_mut(app.active);
    // The time row keeps clear of the button from its next draw.
    tab.panes_mut().for_each(|pane| pane.frame.button_px = 0.0);
    for (strip, button, ..) in &feet {
        let frame = &mut tab.pane_mut(strip.at.1).frame;
        frame.button_px = frame.area.map_or(0.0, |area| button.takes(area));
    }
    let menus = &mut tab.ui.menus;
    let (mut addressed, mut requests) = (Vec::new(), Vec::new());
    for (strip, button, name, warning) in &feet {
        let foot = crate::layout_strip::Foot {
            strip,
            button,
            name,
            warning,
            open: dialogs.model_state.strip_open(strip.at),
        };
        let (actions, rect) = dialogs.with_updates(
            |response| requests.extend(dialog_requests(response.model_effects)),
            |_, session| {
                let model = StripModel::of(book, session.state(), strip);
                crate::layout_strip::draw_foot(ui, &foot, model, session)
            },
        );
        let id = format!("layout_strip.{}", strip.pane);
        menus
            .publish(id, *name, rect, Some(OPEN_STRIP_CAPABILITY_ID))
            .selected = foot.open;
        addressed.extend(dialogs.model_state.take_strip(strip.at, actions));
    }
    (addressed, requests)
}
