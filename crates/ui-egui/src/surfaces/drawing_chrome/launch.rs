//! Opt-in drawing-chrome launch scenarios and the note placement policy.
//! Normal editing stays on the ordinary owner; only scripted requests live here.
#![cfg(any(feature = "drawing-harness", test))]

use super::Chrome;
use quantick_ui_model::drawing_chrome::scenario;
use scenario::launch_env::DrawingChromeLaunch;

impl Chrome<'_> {
    pub fn queue_launch(&mut self, input: DrawingChromeLaunch) {
        self.view.rejected_tab = input.rejected_tab;
        self.emit(super::Intent::Scenario(scenario::Intent::QueueLaunch(
            input.launch,
        )));
    }
    pub fn apply_launch(&mut self) {
        let mut effects = self.emit(super::Intent::Scenario(scenario::Intent::ApplyLaunch));
        if let Some(scenario::Effect::Launch {
            inspector_position,
            bar_position,
        }) = effects.take_scenario()
        {
            if inspector_position.is_some() {
                self.view.inspector.max_width = None;
            }
            if let Some([x, y]) = bar_position {
                self.view
                    .bar
                    .bar
                    .state
                    .set_manual(quantick_drawings::Px::new(x, y));
            }
        }
        if let Some(tab) = self.view.rejected_tab.take() {
            tracing::warn!(tab, "unknown drawing inspector tab");
        }
    }
}
/// Binds the model's note plan to the host's timestamp vocabulary.
pub(crate) struct NotePlacement;
impl NotePlacement {
    pub fn point(
        plan: scenario::NotePlacement,
        time: Option<i64>,
    ) -> quantick_drawings::ChartPoint {
        quantick_drawings::ChartPoint::at_time(plan.slot as f32 + 0.5, plan.price, time)
    }
    pub fn tool() -> Option<quantick_drawings::DrawingTool> {
        quantick_drawings::DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.holds_text())
    }
}

#[cfg(test)]
mod tests;
