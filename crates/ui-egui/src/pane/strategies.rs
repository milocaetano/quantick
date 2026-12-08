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
//! held, or out of tape; `quantick_ui_model::pane_strategies::badge_scene`
//! lays it out, so the sentence a trader reads is the sentence a test asserts.

pub use quantick_ui_model::pane_strategies::drawing_region;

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
    quantick_ui_model::pane_strategies::badge_text(
        instance,
        anchors.on_drawing(id).count(),
        &drawings.items()[index],
        drawings.all_hidden(),
        closed_slots,
    )
}
