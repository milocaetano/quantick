//! Where the drawings with an alert wear their alarm clock on one pane: the
//! pane's own, and those another chart lends it.

use quantick_workspace::layout_document::LayoutId;

use super::band::{self, Band};
use super::projection::DrawingProjection;
use super::{Mark, Marks};
use crate::{ChartPoint, Px, PxRect};

#[cfg(test)]
#[path = "alarm_marks_tests.rs"]
mod alarm_marks_tests;

/// The pane's bands, its right edge for marks and its slot count.
type On<'a> = (&'a [Band], f32, usize);

impl<'a> DrawingProjection<'a> {
    /// The mark, and the band that clips it, of each drawing of `own` that
    /// paints here and `alerted` accepts.
    pub fn alarm_marks(
        &'a self,
        own: &'a Marks,
        on: On<'a>,
        alerted: impl Fn(&Mark) -> bool + 'a,
    ) -> impl Iterator<Item = (Px, PxRect)> + 'a {
        let items = own.items().iter().enumerate();
        items
            .filter(move |(index, drawing)| own.is_visible(*index) && alerted(drawing))
            .filter_map(move |(_, drawing)| self.alarm_mark(drawing, &drawing.points, on))
    }

    /// [`Self::alarm_marks`] for the drawings `source` lends a chart showing
    /// layout `viewer`, where [`Self::shared_scenes`] paints them.
    pub fn lent_alarm_marks(
        &'a self,
        (source, viewer): (&'a Marks, Option<LayoutId>),
        on: On<'a>,
        alerted: impl Fn(&Mark) -> bool + 'a,
    ) -> impl Iterator<Item = (Px, PxRect)> + 'a {
        source
            .lent_to(viewer)
            .filter(move |(_, drawing)| alerted(drawing))
            .filter_map(move |(_, drawing)| {
                let (anchors, _) = self.reproject(drawing)?;
                self.alarm_mark(drawing, &anchors, on)
            })
    }

    /// [`crate::alerts::mark_point`] for `drawing` at `anchors`, left of
    /// `history_right` so the mark stays off the live lane.
    fn alarm_mark(
        &self,
        drawing: &Mark,
        anchors: &[ChartPoint],
        (bands, history_right, total): On<'_>,
    ) -> Option<(Px, PxRect)> {
        let band = band::band_of(bands, drawing)?;
        let scale = band.scale.as_ref()?;
        let points: smallvec::SmallVec<[Px; 4]> = anchors
            .iter()
            .map(|anchor| self.drawing_screen_point(*anchor, history_right, total, scale))
            .collect();
        let ctxt = self.draw_context(drawing, scale, band, true);
        let handles = drawing.tool.handles(band.rect, &points, &ctxt);
        let right = band.rect.right().min(history_right);
        let area = PxRect::from_min_max(band.rect.min, Px::new(right, band.rect.bottom()));
        let at = crate::alerts::mark_point(drawing.tool.id(), &points, &handles, area)?;
        Some((at, band.rect))
    }
}
