//! The layout strip and the delete confirmation it opens, painted: what a
//! click on either asks for is applied by the layout adapter.

use super::LayoutAdapter;
use crate::app::{GatewayPort as _, QuantickApp};
use crate::pane::PaneSide;
use crate::scene_painter::EguiRect;
use quantick_ui_model::layout_dialogs::{Effects, Intent, StripAction};
use quantick_ui_model::layout_ops::delete_prompt;
use quantick_ui_model::layout_strip::{StripModel, dialog_requests};

/// Draw one strip in every visible pane footer and apply their addressed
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
        app.chrome.dialogs.update(Intent::AnswerDelete(false));
        return;
    };
    let answer = (app.chrome.dialogs)
        .with_pass(
            quantick_ui_model::Slot::Overlay,
            |_| {},
            |view, _| view.confirm(ctx, &prompt),
        )
        .flatten();
    match answer {
        Some(true) => app.confirm_layout_delete(),
        Some(false) => {
            app.chrome.dialogs.update(Intent::AnswerDelete(false));
        }
        None => {}
    }
}

/// Compose the shared catalogue into each visible pane without making the
/// root application implementation own the per-frame walk.
fn pane_strip_actions(
    app: &mut LayoutAdapter<'_>,
    ui: &mut eframe::egui::Ui,
) -> (Vec<(u64, PaneSide, StripAction)>, Vec<Effects>) {
    let footers = app.tabs[app.active]
        .panes()
        .filter_map(|(pane, side)| Some((side, pane.id, pane.frame.layout_strip?)));
    let strips = app.reads().strips(footers);
    let (dialogs, book) = (&mut app.chrome.dialogs, app.store.book());
    let (mut addressed, mut requests) = (Vec::new(), Vec::new());
    for strip in strips {
        let actions = dialogs.with_updates(
            |response| requests.extend(dialog_requests(response.model_effects)),
            |_, session| {
                let model = StripModel::of(book, session.state(), &strip);
                crate::layout_strip::draw(ui, strip.rect.egui(), strip.pane, model, session)
            },
        );
        let (tab, pane) = strip.at;
        addressed.extend(actions.into_iter().map(|action| (tab, pane, action)));
    }
    (addressed, requests)
}
