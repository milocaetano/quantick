//! Paints the strip that says and asks what a lock script did of the chart's last
//! orders: `quantick_ui_model::lock_strip`'s scene, and its question's buttons.

use eframe::egui;
use quantick_chart::geometry::PixelRect;
use quantick_engine::civil::TzOffset;
use quantick_paper::route::Route;
use quantick_ui_model::lock_strip::press_guard::PressGuard;
use quantick_ui_model::lock_strip::{Around, BANNER_AREA, CARD_AREA, LockStrip};

use crate::scene_painter::{FontMeasure, paint, pixel_rect};
use crate::shell::Tab;

/// Paint it on the chart of `tab` that sent the order, once that chart is painted, with the
/// `ui` it stands in: the canvas, a floating chart's layer or its own window. The
/// question answered just now, and whether with a yes.
pub(crate) fn draw(ui: &egui::Ui, tab: &Tab, tz: TzOffset) -> Option<(String, bool)> {
    let broker = tab.paper.account().route_kind() != Route::Sim;
    let strip = LockStrip::read(tab.paper.lock_notices(), tz, broker)?;
    let ctx = ui.ctx();
    let above = [BANNER_AREA, crate::surfaces::agent_popup::ID];
    let frame = &tab.pane(tab.strip_side()).frame;
    let hangs = above.into_iter().filter_map(|id| shown(ctx, id));
    let around = Around {
        // Never the position card's anchor: that one goes with its layer.
        pane: frame.chart_area,
        card: shown(ctx, CARD_AREA).filter(|_| !tab.paper.account().is_flat()),
        above: hangs.chain(frame.indicator_legend).collect(),
        pointer: ctx.pointer_hover_pos().map(Into::into),
    };
    let palette = crate::theme::get(ctx);
    let laid = strip.scene(&around, &palette.resolved, &FontMeasure(ctx, &palette))?;
    let (Some(asks), Some(buttons)) = (strip.asks, laid.buttons) else {
        let mut painter = ui.painter().clone();
        if frame.docked && !tab.canvas.state.floating().is_empty() {
            // One of those may cover the docked chart's top; no press meets the strip.
            let id = egui::Id::unique("lock_message");
            painter.set_layer_id(egui::LayerId::new(egui::Order::Middle, id));
        }
        paint(&painter, egui::Pos2::ZERO, &laid.prims, &palette);
        return None;
    };
    // A place of its own over the chart, so a press on it is none on the chart.
    let (id, card) = (egui::Id::unique("lock_question"), rect(laid.card));
    let area = egui::Area::new(id).fixed_pos(card.min).constrain(false);
    if ui.layer_id().order == egui::Order::Middle {
        // Above the floating chart it belongs to, whichever was pressed last.
        ctx.set_sublayer(ui.layer_id(), area.layer());
    }
    let shown = area.show(ctx, |ui| {
        ui.allocate_rect(card, egui::Sense::hover());
        paint(ui.painter(), egui::Pos2::ZERO, &laid.prims, &palette);
        // Clicked, never focused: no key answers.
        [0, 1].map(|n: usize| ui.interact(rect(buttons[n]), id.with(n), egui::Sense::CLICK))
    });
    let [yes, no] = shown.inner;
    let (now, down) = ctx.input(|i| (i.time, i.pointer.any_down()));
    let over = laid.is_over(around.pointer);
    let mut guard: PressGuard = ctx.data(|data| data.get_temp(id)).unwrap_or_default();
    let at = [buttons[0][0], buttons[0][1]];
    let admits = guard.admits(&asks.key, at, now, over, down);
    ctx.data_mut(|data| data.insert_temp(id, guard));
    (admits && (yes.clicked() || no.clicked())).then(|| (asks.id, yes.clicked()))
}

fn rect([left, top, right, bottom]: [f32; 4]) -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom))
}

/// Where the area `id` stands on screen, while it is shown.
fn shown(ctx: &egui::Context, id: &'static str) -> Option<PixelRect> {
    let id = egui::Id::unique(id);
    let layer = egui::LayerId::new(egui::Order::Middle, id);
    ctx.memory(|memory| {
        let visible = memory.areas().is_visible(&layer);
        visible.then(|| memory.area_rect(id))?.map(pixel_rect)
    })
}
