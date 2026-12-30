//! What is under the pointer, answered off the geometry the last frame
//! painted: the control plane's cursor scope, the overlay plot a double
//! click opens the settings of, and the shared marks another pane holds.
//!
//! All of it is a pull operation — nothing here runs on the frame loop. It
//! reads the projection `draw_chart` cached (`last_projection`) rather than
//! re-measuring a world a gesture may have moved. [`PaneHitTest`] is
//! that cached geometry lent out for one question: the frame the draw
//! published, the price view it was scaled by, the drawings and the tape it
//! painted, and the projection every pixel is read back through. It never
//! holds the pane, so the same answers serve a gesture, the control plane's
//! cursor scope and a test that never lays a pane out.

use eframe::egui;

use crate::bands;
use crate::chart::PriceScale;
use crate::drawings::{Drawing, Drawings, egui_rect, pos, px};
use crate::orderflow_view::OrderflowView;
use crate::price_view::PriceView;
use crate::scene_painter::EguiRect;
use quantick_chart::indicator_session::SlotId;
use quantick_drawings::DrawingBand;
use quantick_orderflow::LaneSide;

use super::PaneFrame;
use super::SharedSource;
use super::render_registry::{TextFonts, paint_scene};
use quantick_chart_interaction::pane::CanvasHit;
use quantick_drawings::gesture::DrawingProjection;

/// One drawing resolved under the pointer for an on-demand control capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ControlDrawingHit {
    pub id: quantick_drawings::DrawingId,
    pub tool_id: &'static str,
    pub label: String,
    pub user_label_present: bool,
    pub handle_index: Option<usize>,
    pub selected: bool,
    pub locked: bool,
}

/// Semantic meaning of the pointer over one chart pane.
///
/// Coordinates are kept internal here. `app::control` owns the transport DTO
/// and converts every float into a canonical decimal string, preventing UI
/// types and non-canonical JSON numbers from leaking onto the wire.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ControlPointerHit {
    pub screen_x_px: f32,
    pub screen_y_px: f32,
    pub band: String,
    pub axis_value: Option<f64>,
    pub axis_unit: String,
    pub slot: Option<usize>,
    pub bar: Option<quantick_engine::Bar>,
    pub flow_cell: Option<crate::orderflow_view::FlowCellHit>,
    pub drawing: Option<ControlDrawingHit>,
}

/// The geometry the last frame painted, lent out for a hit test. See the
/// module docs.
pub(crate) struct PaneHitTest<'a> {
    pub(super) frame: &'a PaneFrame,
    /// The candles' price view: what every mark is projected on.
    pub(super) price_view: &'a PriceView,
    /// The price view of the side under `hover_pos`.
    pub(super) pointed_view: &'a PriceView,
    pub(super) drawings: &'a Drawings,
    pub(super) orderflow: Option<&'a OrderflowView>,
    pub(super) hover_pos: Option<quantick_drawings::Px>,
    pub(super) projection: DrawingProjection<'a>,
}

impl PaneHitTest<'_> {
    /// What a pointer at `pos` grabs among `source`'s shared marks, on the
    /// projection the last frame cached — see
    /// `quantick_drawings::gesture::DrawingProjection::shared_pick_in`.
    pub(crate) fn shared_pick(
        &self,
        source: &Drawings,
        pos: egui::Pos2,
    ) -> Option<(usize, Option<usize>)> {
        if !source.items().iter().any(Drawing::shared) {
            return None;
        }
        let (_, history_right, total, _) = self.last_projection()?;
        // Only the band the pointer is in: a mirrored CVD level and a
        // mirrored price level can be one pixel apart on screen and mean
        // unrelated things, exactly as they can on the pane that owns them.
        let band = bands::band_at(&self.frame.bands, px(pos))?;
        let source = (source, self.drawings.layout());
        self.projection
            .shared_pick_in(source, px(pos), band, (history_right, total))
    }

    /// Paint the shared drawings that live on `source`, re-expressed on this
    /// pane, each clipped to its band.
    pub(crate) fn paint_shared_from(&self, painter: &egui::Painter, source: SharedSource<'_>) {
        if !source.drawings.items().iter().any(Drawing::shared) {
            return;
        }
        let Some((_, history_right, total, _)) = self.last_projection() else {
            return;
        };
        self.projection.shared_scenes(
            (source, self.drawings.layout()),
            &self.frame.bands,
            (history_right, total),
            (
                &TextFonts(painter.ctx()),
                &crate::theme::get(painter.ctx()).resolved,
            ),
            &mut |rect, scene| paint_scene(&painter.with_clip_rect(egui_rect(rect)), scene),
        );
    }

    /// The alarm clock on each drawing shown here that has an alert: this
    /// pane's own, or those `lent` to it.
    pub(crate) fn paint_alarm_marks(
        &self,
        painter: &egui::Painter,
        lent: Option<SharedSource<'_>>,
        alerts: &quantick_alerts::AlertBook,
    ) {
        let Some((_, history_right, total, _)) = self.last_projection() else {
            return;
        };
        let on = (&self.frame.bands[..], history_right, total);
        let alerted = |drawing: &Drawing| {
            let target = drawing.durable_identity.as_ref();
            target.is_some_and(|target| alerts.drawing_alert_count(target) > 0)
        };
        let palette = crate::theme::get(painter.ctx());
        let accent = painter.ctx().global_style().visuals.selection.stroke.color;
        let ink =
            quantick_appearance::scene::Ink::Rgba(crate::scene_painter::premultiplied(accent));
        let paint = |(at, clip): (quantick_drawings::Px, quantick_drawings::PxRect)| {
            let prims = quantick_ui_model::drawing_chrome::scene::alert_marker([at.x, at.y], ink);
            let clipped = painter.with_clip_rect(egui_rect(clip));
            crate::scene_painter::paint(&clipped, egui::Pos2::ZERO, &prims, &palette);
        };
        match lent {
            None => (self.projection.alarm_marks(self.drawings, on, alerted)).for_each(paint),
            Some(source) => {
                let from = (source.drawings, self.drawings.layout());
                (self.projection.lent_alarm_marks(from, on, alerted)).for_each(paint);
            }
        }
    }

    /// This pane's own projection, rebuilt from the geometry the last
    /// draw cached. `None` before the pane has drawn once, or while it has
    /// no price range to project against.
    pub(crate) fn last_projection(&self) -> Option<(egui::Rect, f32, usize, PriceScale)> {
        let chart = self.frame.chart_area?.egui();
        let auto = self.frame.auto_range?;
        let scale = self.price_view.scale(
            auto,
            self.frame.chart_top,
            self.frame.chart_top + self.frame.chart_height,
        );
        let history_right = self.frame.candles_right.unwrap_or(chart.right());
        Some((
            crate::bands::drawing_area(chart, self.frame.candles_right),
            history_right,
            self.projection.series.slots(),
            scale,
        ))
    }

    /// Resolve the pointer against the exact geometry the last frame painted.
    ///
    /// This is deliberately a pull operation. The normal frame loop only
    /// records the position it already needs for the crosshair; bar, price,
    /// L2 cell, and drawing hit-testing happen here only when a control client
    /// requests the cursor scope.
    #[must_use]
    pub(crate) fn control_pointer_hit(&self) -> Option<ControlPointerHit> {
        let (at, area) = (self.hover_pos?, self.frame.chart_area?);
        let (position, chart) = (pos(at), area.egui());
        let flow_chart = crate::scene_painter::flow_rect(chart);
        let plot = self.frame.sides.plot(flow_chart).egui();
        if !plot.contains(position) {
            return None;
        }
        let on_tape = self
            .frame
            .sides
            .side_at(flow_chart, [position.x, position.y])
            == Some(LaneSide::Tape);
        let band = bands::band_at(&self.frame.bands, at)
            .or_else(|| on_tape.then(|| self.frame.bands.first()).flatten())?;
        let history_right = self.frame.candles_right.unwrap_or_else(|| chart.right());
        let total = self.projection.series.slots();

        // The same question the axis compass paints the answer to, asked
        // through the same owner: a client reading the cursor and a trader
        // reading the axis may not be told two different bars.
        let slot = (total > 0 && position.x <= history_right)
            .then(|| {
                self.projection
                    .viewport
                    .slot_at_x(position.x, history_right, total)
            })
            .flatten();
        let axis_value = if on_tape {
            let tape = self.frame.sides.rect(flow_chart, LaneSide::Tape);
            self.frame.auto_range.map(|auto| {
                self.pointed_view
                    .scale(auto, tape.top, tape.bottom)
                    .price_at(position.y)
            })
        } else {
            band.scale.as_ref().map(|scale| scale.price_at(position.y))
        };
        // What the pointer's y means on this band. A time-only band has no
        // value axis of its own, so y is read on the pane's price axis, which
        // is what `axis_value` below is computed from.
        let axis_unit = match &band.key {
            DrawingBand::Price | DrawingBand::AllBands => "price".to_owned(),
            DrawingBand::Indicator(_) => "indicator_value".to_owned(),
        };

        let drawing_pick = self
            .projection
            .drawing_handle_at(self.drawings, at, band, history_right, total)
            .map(|(index, handle)| (index, Some(handle)))
            .or_else(|| {
                self.projection
                    .drawing_at(self.drawings, at, band, history_right, total)
                    .map(|index| (index, None))
            });
        let drawing = drawing_pick.and_then(|(index, handle_index)| {
            let drawing = self.drawings.items().get(index)?;
            Some(ControlDrawingHit {
                id: drawing.id,
                tool_id: drawing.tool.id(),
                label: drawing.public_label(index),
                user_label_present: drawing.has_typed_name(),
                handle_index,
                selected: self.drawings.selected_id() == Some(drawing.id),
                locked: drawing.locked,
            })
        });

        let flow_cell = self.orderflow.and_then(|orderflow| {
            orderflow.control_flow_cell_at(
                area,
                self.projection.viewport,
                total,
                history_right,
                self.pointed_view.is_inverted(),
                at,
            )
        });
        let band_name = crate::control::drawing_band_name(&band.key);
        Some(ControlPointerHit {
            screen_x_px: position.x,
            screen_y_px: position.y,
            band: band_name.to_owned(),
            axis_value,
            axis_unit,
            slot,
            bar: slot.and_then(|slot| self.projection.series.candle_at_slot(slot).cloned()),
            flow_cell,
            drawing,
        })
    }

    /// What a double click at `pos` lands on in the candles' canvas, on the
    /// history side of the lane divider — see `DrawingProjection::canvas_hit`.
    /// A right lane (tape, book or heatmap), an axis or the legend is none of
    /// it. Runs on a double click only.
    pub(crate) fn canvas_hit(&self, pos: egui::Pos2) -> Option<CanvasHit> {
        let chart = Some(self.frame.chart_area?.egui()).filter(|chart| chart.contains(pos))?;
        if !bands::drawing_area(chart, self.frame.candles_right).contains(pos) {
            return None;
        }
        let band = bands::band_at(&self.frame.bands, px(pos))?;
        let right = self.frame.candles_right.unwrap_or_else(|| chart.right());
        let total = self.projection.series.slots();
        self.projection
            .canvas_hit(self.drawings, px(pos), band, right, total)
    }

    /// Which overlay indicator's plotted geometry a pointer at `pos` is sitting
    /// on, if any — the fourth place a double click opens settings from:
    /// `IndicatorViews::overlay_plot_at` asked through the projection the
    /// *last* frame drew (no gesture re-measures a world it moved).
    /// Runs on a double click only.
    pub(super) fn overlay_plot_at(&self, pos: egui::Pos2) -> Option<SlotId> {
        let (chart, right, total, scale) = self.last_projection()?;
        let viewport = self.projection.viewport;
        let (start, end) = viewport.visible_range(chart.width(), total);
        let closed = self.projection.series.closed_slots();
        let pick = quantick_chart::indicator_views::ColumnPick {
            visible: start..end,
            partial_slot: (closed < total).then_some(closed),
            candle_width: viewport.candle_width(),
            pointer: (pos.x, pos.y),
        };
        self.projection.indicators.overlay_plot_at(
            &pick,
            |row| viewport.x_center(row, right, total),
            |value| scale.y(value),
            (chart.top(), chart.bottom()),
        )
    }
}
