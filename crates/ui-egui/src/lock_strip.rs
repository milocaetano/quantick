//! Paints the strip that says what a lock script said of the chart's last
//! orders: `quantick_ui_model::lock_strip`'s scene.

use eframe::egui;
use quantick_chart::geometry::PixelRect;
use quantick_engine::civil::TzOffset;
use quantick_ui_model::lock_strip::{Around, LockStrip};

use crate::scene_painter::{FontMeasure, paint, pixel_rect};
use crate::shell::Tab;

/// The position card's area (`paper_hud.rs`).
pub(crate) const CARD_AREA: &str = "paper_position_hud";
/// The unreadable-rules banner's area (`discipline_window.rs`).
pub(crate) const BANNER_AREA: &str = "lock-unreadable";

/// Paint it on the chart of `tab` in `ui`, once everything it keeps clear of was
/// drawn this frame.
pub(crate) fn draw(ui: &egui::Ui, tab: &Tab, tz: TzOffset) {
    let Some(strip) = LockStrip::read(tab.paper.lock_notices(), tz) else {
        return;
    };
    let ctx = ui.ctx();
    let above = [BANNER_AREA, crate::surfaces::agent_popup::ID];
    let around = Around {
        pane: (tab.focused_pane().paper_hud_anchor()).map(|(pane, _)| pane),
        card: shown(ctx, CARD_AREA).filter(|_| !tab.paper.account().is_flat()),
        above: above.into_iter().filter_map(|id| shown(ctx, id)).collect(),
    };
    let palette = crate::theme::get(ctx);
    let prims = strip.scene(&around, &palette.resolved, &FontMeasure(ctx, &palette));
    paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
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
