//! Bubble magnification over the pane owner's narrow port. One rule says
//! which bubbles a pane may size; the pane's size sliders and
//! `orderflow.bubbles.size.set` both ask it, so they cannot disagree.
use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_control::{error::ControlError, id::PreconditionId, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::bubble_scale::{
    BUBBLE_SCALE, BubbleScaleInput, BubbleScaleResult, BubbleScaleTarget,
    DISPLAY_ACTIVE_PRECONDITION, TICK_CHART_PRECONDITION,
};
use quantick_control_wire::held::Invariant as _;

/// What the bubble size rule reads about a pane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BubbleScalePane {
    /// The pane draws tick bars.
    pub tick_chart: bool,
    /// The aggression bubbles over the candles are switched on.
    pub candle_bubbles: bool,
    /// The pane shows the tape alone, so no candle is drawn.
    pub tape_only: bool,
    /// The tape is on the canvas and draws its bubbles.
    pub tape_bubbles: bool,
}

impl BubbleScalePane {
    /// The facts this config gives a pane; `tick_chart` says its bars are ticks.
    #[must_use]
    pub fn of(config: &quantick_orderflow::HeatmapConfig, tick_chart: bool) -> Self {
        Self {
            tick_chart,
            candle_bubbles: config.show_aggressions,
            tape_only: config.tape_only(),
            tape_bubbles: config.lane_aggressions_drawn(),
        }
    }

    /// The one rule for sizing bubbles: candle bubbles on a tick chart that
    /// draws them beside its candles, Tape bubbles wherever the tape draws
    /// them.
    #[must_use]
    pub fn may_scale(self, target: BubbleScaleTarget) -> bool {
        match target {
            BubbleScaleTarget::Candle => self.tick_chart && self.candle_bubbles && !self.tape_only,
            BubbleScaleTarget::Tape => self.tape_bubbles,
        }
    }

    /// Whether `target` may be sized, by [`Self::may_scale`].
    ///
    /// # Errors
    ///
    /// Names which part of the rule `target` fails.
    pub fn admit(self, target: BubbleScaleTarget) -> Result<(), ScaleRefusal> {
        if target == BubbleScaleTarget::Candle && !self.tick_chart {
            Err(ScaleRefusal::NotTickChart)
        } else if self.may_scale(target) {
            Ok(())
        } else {
            Err(ScaleRefusal::DisplayInactive)
        }
    }
}

/// Which part of the size rule a target fails, so a caller branches on the
/// reason instead of parsing a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleRefusal {
    /// Candle bubble size on a pane that does not draw tick bars.
    NotTickChart,
    /// The target's bubbles are not drawing on the pane.
    DisplayInactive,
}

impl From<ScaleRefusal> for ControlError {
    fn from(refusal: ScaleRefusal) -> Self {
        match refusal {
            ScaleRefusal::NotTickChart => refused_precondition(
                TICK_CHART_PRECONDITION,
                "candle bubble size requires a tick chart",
                "switch the pane to a tick chart, or size the tape target",
            ),
            ScaleRefusal::DisplayInactive => refused_precondition(
                DISPLAY_ACTIVE_PRECONDITION,
                "the requested bubble display is not active",
                "switch the target's bubbles on (orderflow.bubbles reports them), then call again",
            ),
        }
    }
}

/// A refusal of a declared precondition: not retryable as sent, it names the
/// precondition and the step that meets it.
pub(crate) fn refused_precondition(
    precondition: &'static str,
    message: &str,
    next_step: &str,
) -> ControlError {
    let mut error = ControlError::invalid_request(message);
    error.context.violated_precondition = Some(
        PreconditionId::new(precondition)
            .invariant("bubble precondition IDs are valid registry IDs"),
    );
    error.context.next_steps = vec![next_step.to_owned()];
    error
}

/// The size capability's narrow port on the pane: the facts the rule reads,
/// and setting a gain the rule admitted. The policy stays here.
pub trait BubbleScalePort {
    /// The pane's facts for [`BubbleScalePane::admit`]; refuses a pane
    /// without an order-flow view.
    fn bubble_scale_pane(&self) -> Result<BubbleScalePane, ControlError>;
    /// Set `target`'s gain to `scale`; answers whether the look changed and
    /// the gain the owner keeps.
    fn set_bubble_scale(
        &mut self,
        target: BubbleScaleTarget,
        scale: f32,
    ) -> Result<(bool, f32), ControlError>;
}

pub fn register<H: AddressedPanePort<Pane: BubbleScalePort> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<BubbleScale, H, A>(registry)
}

/// `bubble_scale`: the call, run on the addressed pane.
pub struct BubbleScale;

impl<H: AddressedPanePort<Pane: BubbleScalePort> + ?Sized> Call<H> for BubbleScale {
    type Input = BubbleScaleInput;
    type Answer = BubbleScaleResult;
    const SPEC: CallSpec = CallSpec::traced(BUBBLE_SCALE);

    fn run<A: JournalAccess>(
        input: BubbleScaleInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<BubbleScaleResult, ControlError> {
        let scale = input.validated_scale()?;
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        apply_pane(pane, input, scale)
    }
}

fn apply_pane<P: BubbleScalePort + ?Sized>(
    pane: &mut P,
    input: BubbleScaleInput,
    scale: f32,
) -> Result<BubbleScaleResult, ControlError> {
    pane.bubble_scale_pane()?.admit(input.target)?;
    let (changed, kept) = pane.set_bubble_scale(input.target, scale)?;
    input.result(kept, changed)
}

use quantick_operability::{Mapping, Source, UiBehaviour};
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "orderflow.bubbles.size.set",
    title: "Adjust Tape and tick-chart bubble size independently",
    reach: "drag a side's Bubbles glyph on the flow pane's header up or down, it catches on 1x; Order flow settings, Bubble size",
    keys: &[(
        Source::Authored,
        "each side's Bubbles glyph takes the drag while its bubbles may be sized",
    )],
    mapping: Mapping::Capabilities(&["orderflow.bubbles.size.set"]),
}];

#[cfg(test)]
#[path = "bubble_scale_tests.rs"]
mod bubble_scale_tests;
