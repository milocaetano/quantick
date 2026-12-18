//! Default-off drawing demo stagers, timestamp projection, and drawing writes.
#![cfg(any(feature = "drawing-harness", test))]
#![allow(clippy::expect_used, reason = "dev-only demo stager")]

use quantick_chart::geometry::PixelRect;
use quantick_drawings::gesture::ParkedHand;
use quantick_drawings::{ChartPoint, DRAWING_TOOLS, DrawingBand, DrawingTool, Drawings, Px};
use quantick_ui_model::drawing_chrome::scenario::{
    self, Anchor, DraftPlan, Effect, GalleryPlan, Intent, Look, ProfilePlan,
};

pub use quantick_ui_model::drawing_chrome::scenario::{
    ProfileFacts, ProfilePreparation, SeriesFacts,
};

const DEMO_OFF_SERIES_LEAD_MS: i64 = 3_600_000;

/// Tool resolution occurs only after the model consumes a ready request.
pub fn resolve_avwap(
    effect: Option<Effect>,
    lookup: impl FnOnce() -> Option<DrawingTool>,
) -> Option<(scenario::AvwapGeometry, DrawingTool)> {
    let Effect::Avwap(geometry) = effect? else {
        return None;
    };
    Some((geometry, lookup()?))
}

pub trait GalleryHost {
    fn project_times(&mut self, time: impl FnMut(usize) -> Option<i64>);
    fn apply_main(
        &self,
        target: &mut impl DrawingRecipient,
        phase: impl FnMut(Intent) -> Option<Effect>,
    ) -> Option<f32>;
    fn apply_bands(&self, target: &mut impl DrawingRecipient);
}

pub trait DraftHost {
    fn project_times(&mut self, time: impl FnMut(usize) -> Option<i64>);
    fn apply(&self, target: &mut impl DrawingRecipient);
    fn hand(&self, chart: PixelRect) -> ParkedHand;
}

pub trait ProfileHost {
    fn project_times(&mut self, time: impl FnMut(usize) -> Option<i64>);
    fn apply(&self, target: &mut impl DrawingRecipient);
    fn carries_inspector(&self) -> bool;
}

trait AnchorHost {
    fn project(&mut self, time: &mut impl FnMut(usize) -> Option<i64>);
    fn apply(&self, target: &mut impl DrawingRecipient) -> bool;
}

impl DraftHost for DraftPlan {
    fn project_times(&mut self, mut time: impl FnMut(usize) -> Option<i64>) {
        for anchor in &mut self.anchors {
            anchor.project(&mut time);
        }
    }
    fn apply(&self, target: &mut impl DrawingRecipient) {
        for anchor in &self.anchors {
            anchor.apply(target);
        }
    }
    fn hand(&self, chart: PixelRect) -> ParkedHand {
        let width = chart.right - chart.left;
        let height = chart.bottom - chart.top;
        ParkedHand {
            position: Px {
                x: chart.left + width * 0.5 + self.hand[0] * width,
                y: chart.top + height * 0.5 + self.hand[1] * height,
            },
            constrain: if self.constrain {
                quantick_drawings::Constrain::Level
            } else {
                quantick_drawings::Constrain::Free
            },
        }
    }
}

impl GalleryHost for GalleryPlan {
    fn project_times(&mut self, mut time: impl FnMut(usize) -> Option<i64>) {
        for anchor in self.anchors.iter_mut().chain(&mut self.bands) {
            anchor.project(&mut time);
        }
    }
    fn apply_main(
        &self,
        target: &mut impl DrawingRecipient,
        mut phase: impl FnMut(Intent) -> Option<Effect>,
    ) -> Option<f32> {
        for anchor in &self.anchors {
            let completed = anchor.apply(target);
            match phase(Intent::GalleryPlaced {
                tool: anchor.tool,
                completed,
                selected: target.selected(),
            }) {
                Some(Effect::KeepSelectedLocal) => target.scope_selected(false),
                Some(Effect::ShareSelected) => target.scope_selected(true),
                _ => {}
            }
        }
        if let Some(Effect::GallerySelection(Some(index))) = phase(Intent::GalleryFinished) {
            target.select(index);
            target.selected_center()
        } else {
            None
        }
    }
    fn apply_bands(&self, target: &mut impl DrawingRecipient) {
        for anchor in &self.bands {
            anchor.apply(target);
        }
    }
}

impl ProfileHost for ProfilePlan {
    fn project_times(&mut self, mut time: impl FnMut(usize) -> Option<i64>) {
        for anchor in &mut self.anchors {
            anchor.project(&mut time);
        }
    }
    fn apply(&self, target: &mut impl DrawingRecipient) {
        for anchor in &self.anchors {
            anchor.apply(target);
            if anchor.select_after {
                target.select(target.len().saturating_sub(1));
            }
        }
    }
    fn carries_inspector(&self) -> bool {
        self.select
    }
}

pub fn apply_recut_marker(
    target: &mut impl DrawingRecipient,
    first: Option<i64>,
    close: Option<f64>,
) {
    if let Some(first) = first
        && let Some(tool) = DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.id() == "horizontal-line")
    {
        let mut anchor = Anchor::new(tool, 0, 0.5, close.unwrap_or(1.0), Look::Default);
        anchor.point.time_ms = Some(first - DEMO_OFF_SERIES_LEAD_MS);
        let placed = anchor.apply(target);
        debug_assert!(placed, "a horizontal line completes on one anchor");
    }
}

#[must_use]
pub fn demo_recut_count(parameter: rust_decimal::Decimal) -> rust_decimal::Decimal {
    use rust_decimal::prelude::ToPrimitive;
    quantick_ui_model::drawing_chrome::scenario::recut_count(
        parameter.to_u64().expect("registered count"),
    )
    .into()
}

impl AnchorHost for Anchor {
    fn project(&mut self, time: &mut impl FnMut(usize) -> Option<i64>) {
        self.point.time_ms = time(self.slot);
    }
    fn apply(&self, target: &mut impl DrawingRecipient) -> bool {
        let completed = target.place(self.tool, &self.band, self.point, self.look);
        if self.finish {
            target.finish()
        } else {
            completed
        }
    }
}

/// Only normal drawing-store operations; no pane, app or arbitrary callback.
pub trait DrawingRecipient {
    fn place(
        &mut self,
        tool: DrawingTool,
        band: &DrawingBand,
        point: ChartPoint,
        look: Look,
    ) -> bool;
    fn finish(&mut self) -> bool;
    /// Show the selection on every timeframe, or keep it to its chart.
    fn scope_selected(&mut self, shared: bool);
    fn selected(&self) -> Option<usize>;
    fn select(&mut self, index: usize);
    fn selected_center(&self) -> Option<f32>;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl DrawingRecipient for Drawings<DrawingTool> {
    fn place(
        &mut self,
        tool: DrawingTool,
        band: &DrawingBand,
        point: ChartPoint,
        look: Look,
    ) -> bool {
        self.place_with(tool, band, point, |tool| {
            let mut payload = tool.default_payload();
            match look {
                Look::Profile { outline } => {
                    if let Some(profile) = payload
                        .as_any_mut()
                        .downcast_mut::<quantick_drawings::FrvpPayload>()
                    {
                        profile.outline_over_heatmap = outline;
                    }
                }
                Look::Avwap => {
                    if let Some(avwap) = payload
                        .as_any_mut()
                        .downcast_mut::<quantick_drawings::AvwapPayload>()
                    {
                        avwap.bands[1].on = true;
                    }
                }
                Look::Tool | Look::Default => {}
            }
            let style = match look {
                Look::Tool | Look::Avwap => tool.default_style(),
                Look::Default | Look::Profile { .. } => quantick_drawings::DrawingStyle::default(),
            };
            quantick_drawings::NewDrawing::explicit(style, payload)
        })
    }
    fn finish(&mut self) -> bool {
        self.finish_draft()
    }
    fn scope_selected(&mut self, shared: bool) {
        if let Some(drawing) = self.selected_mut() {
            drawing.set_all_timeframes(shared);
        }
    }
    fn selected(&self) -> Option<usize> {
        self.selected()
    }
    fn select(&mut self, index: usize) {
        self.select(Some(index));
    }
    fn selected_center(&self) -> Option<f32> {
        let points = &self.items().get(self.selected()?)?.points;
        (!points.is_empty())
            .then(|| points.iter().map(|point| point.bar).sum::<f32>() / points.len() as f32)
    }
    fn len(&self) -> usize {
        self.items().len()
    }
}

#[cfg(test)]
#[path = "drawing_demo_tests.rs"]
mod tests;
