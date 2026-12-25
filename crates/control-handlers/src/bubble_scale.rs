//! Bubble magnification through the pane's order-flow config door. One rule says
//! which bubbles a pane may size; the pane's size sliders and
//! `orderflow.bubbles.size.set` both ask it, so they cannot disagree.
use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::flow_door;
use quantick_control::{error::ControlError, id::PreconditionId, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::bubble_scale::{
    BUBBLE_SCALE, BubbleScaleInput, BubbleScaleResult, BubbleScaleTarget,
    DISPLAY_ACTIVE_PRECONDITION, TICK_CHART_PRECONDITION,
};
use quantick_control_wire::held::Invariant as _;
use quantick_orderflow::ConfigDoor;
use quantick_session::pane_stack::StackPane;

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

pub fn register<
    H: AddressedPanePort<Pane: StackPane<Flow: ConfigDoor>> + ?Sized,
    A: JournalAccess,
>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<BubbleScale, H, A>(registry)
}

/// `bubble_scale`: the call, run on the addressed pane.
pub struct BubbleScale;

impl<H: AddressedPanePort<Pane: StackPane<Flow: ConfigDoor>> + ?Sized> Call<H> for BubbleScale {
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
        let tick_chart = pane.core().series.state.tick_membership().is_some();
        apply(flow_door::of(pane), tick_chart, input, scale)
    }
}

fn apply(
    door: Option<&mut dyn ConfigDoor>,
    tick_chart: bool,
    input: BubbleScaleInput,
    scale: f32,
) -> Result<BubbleScaleResult, ControlError> {
    let door = door.ok_or_else(flow_door::no_view)?;
    BubbleScalePane::of(door.config(), tick_chart).admit(input.target)?;
    let target = quantick_orderflow::BubbleScaleTarget::from(input.target);
    let changed = door.edit_config(&mut |config| {
        config.bubbles.display_scale.try_set(target, scale);
    });
    let kept = door.config().bubbles.display_scale.get(target);
    input.result(kept, changed)
}

#[cfg(test)]
#[path = "bubble_scale_tests.rs"]
mod bubble_scale_tests;
