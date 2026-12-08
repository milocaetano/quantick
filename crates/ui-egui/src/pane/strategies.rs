//! The strategies armed on this pane's drawings, as the chart sees them: the
//! region a drawing marks and the badge that says what the bot riding it is
//! doing. The gate a drawing must pass to be armed is
//! `quantick_drawings::alert_geometry::check_arm`.
//!
//! The instances themselves are the tab's
//! ([`crate::strategy_anchors::TabStrategies`], keyed by pane id); a pane
//! anchors and paints, the kernel (`quantick-strategy`) judges.
//!
//! The badge says what the bot riding a drawing is actually doing — armed,
//! held, or out of tape. The text is produced as a `String` before it is
//! painted, so the sentence a trader reads is the sentence a test asserts.

use eframe::egui;

use crate::drawings::Drawing;
use crate::theme;

use quantick_ui_model::pane_strategies::badge_text;
pub use quantick_ui_model::pane_strategies::drawing_region;

pub(super) fn paint_strategy_badge(
    painter: &egui::Painter,
    (instance, riders): (&crate::strategy_anchors::AnchoredInstance, usize),
    drawing: &Drawing,
    points: &[egui::Pos2],
    all_hidden: bool,
    closed_slots: usize,
) {
    let palette = theme::get(painter.ctx());
    let Some(first) = points.first() else {
        return;
    };
    let anchor = points.iter().fold(*first, |corner, point| {
        egui::pos2(corner.x.min(point.x), corner.y.min(point.y))
    });
    use quantick_strategy::ArmedState;
    let color = match instance.armed.state() {
        ArmedState::Armed => palette.accent(),
        ArmedState::Fired { .. } => palette.amber(),
        ArmedState::InPosition => palette.buy(),
        ArmedState::Done => palette.text_muted(),
        ArmedState::Disarmed { .. } => palette.text_faint(),
    };
    /// Badge label size — the small-annotation size the band chips use.
    const BADGE_FONT_PX: f32 = 11.0;
    /// Ground padding around the label, and the gap that lifts the
    /// badge off the drawing's top-left corner.
    const BADGE_PAD_X_PX: f32 = 3.0;
    const BADGE_PAD_Y_PX: f32 = 2.0;
    const BADGE_LIFT_PX: f32 = 4.0;
    const BADGE_CORNER_PX: f32 = 3.0;
    /// Ground opacity: readable over candles, still a whisper.
    const BADGE_GROUND_ALPHA: f32 = 0.85;
    let text = badge_text(instance, riders, drawing, all_hidden, closed_slots);
    let position = anchor + egui::vec2(BADGE_PAD_X_PX - 1.0, -BADGE_LIFT_PX);
    // A whisper of ground behind the label so it stays readable over
    // candles; galley first, box after, text last.
    let galley = painter.layout_no_wrap(text, palette.label_font(BADGE_FONT_PX), color);
    let rect = egui::Rect::from_min_size(
        position - egui::vec2(BADGE_PAD_X_PX, galley.size().y + BADGE_PAD_Y_PX + 1.0),
        galley.size() + egui::vec2(2.0 * BADGE_PAD_X_PX, 2.0 * BADGE_PAD_Y_PX),
    );
    painter.rect_filled(
        rect,
        BADGE_CORNER_PX,
        palette.canvas().gamma_multiply(BADGE_GROUND_ALPHA),
    );
    painter.galley(
        rect.min + egui::vec2(BADGE_PAD_X_PX, BADGE_PAD_Y_PX),
        galley,
        color,
    );
}

#[cfg(test)]
pub(crate) fn strategy_badge_text(
    anchors: &crate::strategy_anchors::StrategyAnchors,
    drawings: &crate::drawings::Drawings,
    id: crate::drawings::DrawingId,
    closed_slots: usize,
) -> String {
    let Some(instance) = anchors.for_drawing(id) else {
        return String::new();
    };
    let Some(index) = drawings.index_of(id) else {
        return String::new();
    };
    badge_text(
        instance,
        anchors.on_drawing(id).count(),
        &drawings.items()[index],
        drawings.all_hidden(),
        closed_slots,
    )
}
