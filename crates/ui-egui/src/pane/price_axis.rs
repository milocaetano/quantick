//! The price-axis levels a frame's drawings claim, so the axis can stand
//! aside where one of them lands.

use eframe::egui;

use crate::drawings;

/// Coordinates on an axis already spoken for by a chip — a `y` on the price
/// axis, an `x` on the time strip.
///
/// A gridline label is the lowest-priority thing an axis says: it names what a
/// round number is worth, which is exactly what a chip landing on it is
/// already saying about a price or an instant that *matters*. Two of them
/// sharing a row is not two facts, it is an unreadable row.
///
/// Eight, and no more: what an axis draws *itself* — the pointer's or the crosshair's
/// tag, the last price's, two rows while it carries progress, and the day lock's marks.
/// The levels a drawing declares are chained in at the check rather than
/// copied in here, which keeps this off the heap once per frame.
pub(crate) type AxisClaims = smallvec::SmallVec<[f32; 8]>;

/// One price a drawing declares for the price axis to tag.
///
/// Carries both the pixel and the price because the two answer different
/// questions and are read off one scale: the painter needs the height, and
/// anything reading the trader's levels as data needs the number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PriceAxisLevel {
    /// The object that declared it.
    pub id: quantick_drawings::DrawingId,
    /// Where it sits on the axis, in screen pixels.
    pub y: f32,
    /// What that height reads as on the pane's price scale.
    pub price: f64,
    /// The object's own colour — the tag is the object, said on the axis.
    pub color: egui::Color32,
}

/// Every level the visible price-band drawings declare, into `out`.
pub(crate) fn price_axis_levels(
    projection: &quantick_drawings::gesture::DrawingProjection<'_>,
    drawings: &drawings::Drawings,
    chart_rect: egui::Rect,
    history_right: f32,
    total: usize,
    scale: &crate::chart::PriceScale,
    out: &mut Vec<PriceAxisLevel>,
) {
    out.clear();
    let chart = drawings::px_rect(chart_rect);
    projection.axis_levels(
        drawings,
        chart,
        (history_right, total),
        scale,
        &mut |drawing, y| {
            out.push(PriceAxisLevel {
                id: drawing.id,
                y,
                price: scale.price_at(y),
                color: drawings::painted_color(drawing),
            });
        },
    );
}

/// What the price axis may not write a round number over this frame.
///
/// Two sources, kept apart because they are *stored* differently and not
/// because they mean different things: the chips the axis draws itself are a
/// pair that fits inline, and the levels are the list already gathered for
/// painting, borrowed rather than copied into a third container once a frame.
pub struct PriceAxisClaims<'a> {
    /// The pointer's tag and the last-price chip.
    pub(super) marks: AxisClaims,
    /// One per level a drawing declared.
    pub(super) levels: &'a [PriceAxisLevel],
}

impl PriceAxisClaims<'_> {
    /// Every claimed height, from both sources, allocating nothing.
    pub(super) fn heights(&self) -> impl Iterator<Item = f32> + Clone + '_ {
        self.marks
            .iter()
            .copied()
            .chain(self.levels.iter().map(|level| level.y))
    }
}
