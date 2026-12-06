//! A pane's own marks on one band, as scenes: the objects of one pass and the
//! draft in flight. The same shape as [`DrawingProjection::shared_scenes`]:
//! the owner decides what paints, in which pass and with which style; the
//! window lowers each scene to its painter, in the order handed over.

use smallvec::SmallVec;

use super::band::{self, Band};
use super::projection::DrawingProjection;
use super::shared::SharedSource;
use super::{Mark, Marks};
use crate::{ChartPoint, DrawContext, DrawingBand, MarkScene, Px, TextMetrics};

#[cfg(test)]
#[path = "band_scenes_tests.rs"]
mod band_scenes_tests;

/// Which side of the candles a drawing pass paints on. One function serves
/// both, taking this rather than being copied: projection, band filter,
/// off-series fade and style resolution are the same work either way, and a
/// second copy would drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawPass {
    /// Before the candles: the object's own body, for the few tools that are
    /// context rather than annotation. See [`crate::MarkTool::paint_under`].
    UnderCandles,
    /// After the candles: everything else, plus halo, handles and badges.
    OverCandles,
}

/// The object an over-pass scene belongs to and its anchors on screen: what
/// the window's off-band caret reads. `None` on the under pass.
pub type OffBandCaret<'s> = Option<(&'s Mark, &'s [Px])>;

/// The draft in flight on one band, ready to paint.
pub struct DraftScene<'m> {
    pub scene: MarkScene,
    pub draft: &'m Mark,
    /// Where the placement hint goes: the last projected anchor, the hovered
    /// one when it completes the geometry. `None` for a draft with no anchor.
    pub cursor: Option<Px>,
}

impl DrawingProjection<'_> {
    /// The scenes of `source`'s own visible marks in `band` (the `band_index`
    /// of its carve), one per object in store order, each handed to `paint`.
    /// The over pass hands each its drawing and screen anchors too, for the
    /// off-band caret the window paints right after the object; the under
    /// pass hands none. Costs nothing on a band with no scale yet.
    pub fn band_scenes(
        &self,
        source: SharedSource<'_>,
        (band, band_index): (&Band, usize),
        pass: DrawPass,
        (history_right, total): (f32, usize),
        (text, appearance): (&dyn TextMetrics, &quantick_appearance::ResolvedTheme),
        paint: &mut dyn FnMut(&MarkScene, OffBandCaret<'_>),
    ) {
        let Some(scale) = band.scale.as_ref() else {
            return;
        };
        let drawings = source.drawings;
        let appearance = drawings.palette().unwrap_or(appearance);
        // One buffer for every object of the pass, cleared between them.
        let mut scene = MarkScene::default();
        for (index, drawing) in drawings.items().iter().enumerate() {
            if !drawings.is_visible(index) || !band::drawing_in_band(drawing, band) {
                continue;
            }
            let points = self.projected_drawing_points(drawing, history_right, total, scale);
            let selected = drawings.selected_id() == Some(drawing.id);
            // An object that crosses every band draws its stroke in each and
            // its readout and handles in the first: three copies of
            // "17 bars 4m 21s" stacked down the screen is not three facts.
            let primary_band = drawing.band != DrawingBand::AllBands || band_index == 0;
            // A mark this chart's data does not back: its anchors are outside
            // the loaded series, or it was drawn on the instrument this tab
            // used to show. It survived the change, because only the trader
            // deletes a drawing, and it says what it is by fading rather than
            // by passing itself off as a level on this market. Same fade the
            // mirrored marks use for the same reason.
            let style = crate::painted_style(drawing);
            let ctxt = DrawContext {
                appearance,
                payload: drawing.payload.as_ref(),
                anchors: &drawing.points,
                scale,
                px_per_bar: self.viewport.px_per_bar(),
                unit: band.unit(),
                primary_band,
                style,
                selected,
                halo: false,
                content_editing: source.content_editing == Some(index),
                text,
            };
            scene.shapes.clear();
            if pass == DrawPass::UnderCandles {
                // The body only. The caret, the badges and the rubber band are
                // chrome about the object, and chrome under the price is
                // chrome nobody can read.
                drawing
                    .tool
                    .paint_under(&mut scene, band.rect, style, &points, &ctxt);
                paint(&scene, None);
                continue;
            }
            // A locked object shows no resize handles: its geometry is not
            // editable, so the affordance would lie.
            drawing.tool.paint(
                &mut scene,
                band.rect,
                style,
                &points,
                &ctxt,
                selected && !drawing.locked && primary_band,
            );
            drawings.observe_scene(&mut scene, drawing, ctxt.text_spacing());
            paint(&scene, Some((drawing, &points)));
        }
    }

    /// The draft `drawings` is placing, as it previews on `band`: both halves
    /// of its tool, completed by the `hover` anchor while it lacks one. `None`
    /// off its band, on a band with no scale, or under hide-all.
    #[must_use]
    pub fn draft_scene<'m>(
        &self,
        drawings: &'m Marks,
        hover: Option<ChartPoint>,
        (band, band_index): (&Band, usize),
        (history_right, total): (f32, usize),
        (text, appearance): (&dyn TextMetrics, &quantick_appearance::ResolvedTheme),
    ) -> Option<DraftScene<'m>> {
        let scale = band.scale.as_ref()?;
        // With hide-all engaged the finished object would be invisible, so
        // the rubber-band must not pretend otherwise (audit M8) — placement
        // itself releases hide-all when it commits, in `place_with`.
        let draft = drawings
            .draft()
            .filter(|draft| band::drawing_in_band(draft, band))
            .filter(|_| !drawings.all_hidden())?;
        let mut points = self.projected_drawing_points(draft, history_right, total, scale);
        // The preview completes the geometry with the hovered anchor, in
        // both screen and chart space, so payload-driven tools can show
        // their real shape while placing.
        let mut anchors: SmallVec<[ChartPoint; 4]> = SmallVec::from_slice(&draft.points);
        if points.len() < draft.tool.required_points()
            && let Some(hover) = hover
        {
            points.push(self.drawing_screen_point(hover, history_right, total, scale));
            anchors.push(hover);
        }
        let ctxt = DrawContext {
            appearance: drawings.palette().unwrap_or(appearance),
            payload: draft.payload.as_ref(),
            anchors: &anchors,
            scale,
            px_per_bar: self.viewport.px_per_bar(),
            unit: band.unit(),
            primary_band: draft.band != DrawingBand::AllBands || band_index == 0,
            style: draft.style,
            selected: false,
            halo: false,
            content_editing: false,
            text,
        };
        // Both halves, in order. A tool whose body lives in the background
        // pass would otherwise preview as an empty outline while it is being
        // dragged out — the profile's own histogram is already folded for a
        // draft, so there is data to show. Over the candles rather than under
        // them: a preview is a thing in flight, and burying it would hide the
        // gesture.
        let mut scene = MarkScene::default();
        draft
            .tool
            .paint_under(&mut scene, band.rect, draft.style, &points, &ctxt);
        draft
            .tool
            .paint(&mut scene, band.rect, draft.style, &points, &ctxt, false);
        Some(DraftScene {
            scene,
            draft,
            cursor: points.last().copied(),
        })
    }
}
