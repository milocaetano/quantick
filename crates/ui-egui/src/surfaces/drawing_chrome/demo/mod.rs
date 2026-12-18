//! Default-off drawing scenarios, consumed at their original frame phases.
#![cfg(any(feature = "drawing-harness", test))]
#[allow(clippy::expect_used, reason = "dev-only demo stager")]
mod gallery;
#[cfg(test)]
mod tests;

#[cfg(test)]
use gallery::Look;
use gallery::{AnchorHost, DrawingRecipient};
#[cfg(test)]
use quantick_drawings::{DRAWING_TOOLS, DrawingTool};

pub(crate) use gallery::{apply_recut_marker, demo_recut_count};

pub(crate) use gallery::{DraftHost, GalleryHost, ProfileHost};
use quantick_ui_model::drawing_chrome::scenario;
pub(crate) use quantick_ui_model::drawing_chrome::scenario::{
    ProfileFacts, ProfilePreparation, SeriesFacts,
};
/// Tool resolution occurs only after the model consumes a ready request.
pub(crate) fn resolve_avwap(
    effect: Option<scenario::Effect>,
    lookup: impl FnOnce() -> Option<quantick_drawings::DrawingTool>,
) -> Option<(scenario::AvwapGeometry, quantick_drawings::DrawingTool)> {
    let scenario::Effect::Avwap(geometry) = effect? else {
        return None;
    };
    Some((geometry, lookup()?))
}

// The parked draft binds the model's normalized offset to the real chart.
use crate::drawings;
use eframe::egui;
use quantick_drawings::gesture::ParkedHand;
use scenario::DraftPlan;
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
    fn hand(&self, chart: egui::Rect) -> ParkedHand {
        ParkedHand {
            position: drawings::px(
                chart.center() + egui::vec2(self.hand[0], self.hand[1]) * chart.size(),
            ),
            constrain: if self.constrain {
                quantick_drawings::Constrain::Level
            } else {
                quantick_drawings::Constrain::Free
            },
        }
    }
}

#[cfg(test)]
pub(crate) use quantick_ui_model::drawing_chrome::scenario::{
    DrawingDraft, DrawingsDemo, FrvpDemo,
};
