//! The layout strip and the delete confirmation it opens, painted: what a
//! click on either asks for is applied by the layout adapter.

use super::LayoutAdapter;
use crate::app::{GatewayPort as _, QuantickApp};
use crate::canvas_layout::MAX_CANVAS_PANES;
use crate::pane::PaneSide;
use crate::scene_painter::EguiRect;
use quantick_ui_model::layout_dialogs::{Effects, Intent};
use quantick_ui_model::layout_ops::panes_on_count;
use quantick_workspace::layout_document::{self, LayoutId};
use smallvec::SmallVec;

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
/// it, and the two buttons. Enter deletes and Escape cancels — both
/// consumed here, so neither reaches the chart's own key handling —
/// and nothing else on the window is touched while it is up.
pub(in crate::app) fn draw_layout_delete_confirm(
    app: &mut LayoutAdapter<'_>,
    ctx: &eframe::egui::Context,
) {
    let Some(id) = app.chrome.dialogs.model_state.pending_delete() else {
        return;
    };
    let Some(layout) = app.store.book().get(id) else {
        let intent = Intent::RequestDelete {
            layout: id,
            exists: false,
        };
        app.chrome.dialogs.update(intent);
        return;
    };
    let name = layout.name.clone();
    // Counted, not collected: the window repaints continuously and only
    // the number is read.
    let showing = panes_on_count(app, id);
    let prompt = quantick_session::prompt::Prompt::layout_delete(&name, showing);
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

type AddressedStripAction = (u64, PaneSide, crate::layout_strip::StripAction);
type PaneStripTarget = (u64, PaneSide, u64, eframe::egui::Rect, LayoutId);

/// Compose the shared catalogue into each visible pane without making the
/// root application implementation own the per-frame walk.
fn pane_strip_actions(
    app: &mut LayoutAdapter<'_>,
    ui: &mut eframe::egui::Ui,
) -> (Vec<AddressedStripAction>, Vec<Effects>) {
    let targets: SmallVec<[PaneStripTarget; MAX_CANVAS_PANES]> = {
        let (tab_id, reads) = (app.tabs.active_id(), app.reads());
        let tab = &app.tabs[app.active];
        tab.panes()
            .filter_map(|(pane, side)| {
                pane.frame
                    .layout_strip
                    .map(EguiRect::egui)
                    .map(|rect| (tab_id, side, pane.id, rect, reads.pane_layout(tab_id, side)))
            })
            .collect()
    };
    let can_add = app.store.book().layouts().len() < layout_document::MAX_LAYOUTS;
    let can_delete = app.store.book().layouts().len() > 1;
    let (dialogs, store) = (&mut app.chrome.dialogs, &*app.store);
    let layouts = store.book().layouts();
    let mut addressed = Vec::new();
    let mut requests = Vec::new();
    for (tab, pane, pane_id, rect, active) in targets {
        let actions = dialogs.with_updates(
            |response| {
                for effect in response.model_effects {
                    if let quantick_ui_model::HostEffect::LayoutDialogs(effect) = effect
                        && effect != Effects::None
                    {
                        requests.push(effect);
                    }
                }
            },
            |_, session| {
                let rename = session
                    .state()
                    .rename()
                    .filter(|rename| rename.tab == tab && rename.pane == pane)
                    .map(|rename| (rename.layout, rename.draft.clone()));
                crate::layout_strip::draw(
                    ui,
                    rect,
                    pane_id,
                    crate::layout_strip::StripModel {
                        layouts,
                        active,
                        rename,
                        can_add,
                        can_delete,
                    },
                    session,
                )
            },
        );
        addressed.extend(actions.into_iter().map(|action| (tab, pane, action)));
    }
    (addressed, requests)
}
