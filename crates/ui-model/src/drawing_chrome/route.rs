//! Routes one frame's [`DrawingChromeAsk`] to its owners, and the effects back.
//!
//! Contract: the host implements [`DrawingHost`] over its owners and calls
//! [`resolve`]. The registered quick-range capability runs synchronously
//! before the remaining ask, so invalid input still leaves the ordinary
//! commands to [`execute`]; a conversion the trader finishes by hand seeds a
//! draft first. The host keeps the clock, the toast, the rail, the journal and
//! the window's workspace file: they arrive as one [`DrawingEffects`].
use super::execute::{self, DrawingDesk, DrawingOutcome};
use super::{DrawingChromeAsk, State, quick_range};
use quantick_alerts::delivery::AlertSink;
use quantick_chart_interaction::pane::PaneSide;
use quantick_chart_interaction::quick_range::PlaceRequest;
use quantick_chart_interaction::quick_range::conversion_plan::PlacementOutcome;
use quantick_control::error::ControlError;
use quantick_control_wire::alerts::DrawingSelector;
use quantick_drawings::{ChartPoint, DrawingId, DrawingTool, presets::PresetStore};
use std::time::Instant;

pub const QUICK_RANGE_REFUSED: &str =
    "The drawing could not be placed; the temporary range is still available.";

/// Notices preserve operation order: an ordinary note following an Undo is
/// deferred by the toast owner. Seven chrome branches can announce in one
/// response; keyboard handling can announce at most three. Inline capacity
/// covers that without a heap queue; a ninth notice spills rather than panics.
#[derive(Default)]
pub struct DrawingEffects {
    pub notices: smallvec::SmallVec<[(String, Instant, crate::toast::Panes); 8]>,
    pub inspector_moved: bool,
    /// Pick this tool as the rail does: a conversion left a draft to finish,
    /// or the bar's pencil was clicked.
    pub arm: Option<DrawingTool>,
    /// The selection's own magnet, when the bar's applied edit moved it.
    pub own_magnet: Option<(DrawingId, bool)>,
}

impl DrawingEffects {
    pub fn note(&mut self, text: impl Into<String>, now: Instant) {
        self.notices.push((text.into(), now, Vec::new()));
    }
    /// Stamp the executor's notices with `now`, keeping their order.
    pub fn absorb(&mut self, outcome: DrawingOutcome, now: Instant) {
        for notice in outcome.notices {
            self.notices.push((notice.text, now, notice.undo));
        }
        self.arm = self.arm.or(outcome.arm);
        self.own_magnet = outcome.own_magnet.or(self.own_magnet);
        self.inspector_moved |= outcome.inspector_moved;
    }
}

/// The owners one execution borrows together.
pub struct Parts<'a, D> {
    pub state: &'a mut State,
    pub presets: &'a mut PresetStore,
    pub desk: D,
    pub alerts: &'a mut dyn AlertSink,
}

/// What the router needs from the window, and no more.
pub trait DrawingHost {
    type Desk<'a>: DrawingDesk
    where
        Self: 'a;
    fn parts(&mut self) -> Parts<'_, Self::Desk<'_>>;
    /// One registered capability, as the trader's own hand.
    fn control_action(
        &mut self,
        capability: &str,
        version: u32,
        input: serde_json::Value,
    ) -> Result<(), ControlError>;
    /// A quick-range operation as its capability's input, or `None` when its
    /// coordinates cannot be serialized. The host owns the wire conversion.
    fn quick_range_input(request: &PlaceRequest, side: PaneSide) -> Option<serde_json::Value>;
    /// The context bar's Create alert: open the editor on this drawing.
    fn open_alert_target(&mut self, selector: DrawingSelector);
    /// The temporary range stands down, view geometry included.
    fn dismiss_quick_range(&mut self);
    /// Every pane hears where the inline editor's caret now is.
    fn sync_inline(&mut self);
    /// The harness's text note, placed where only the window knows.
    #[cfg(any(feature = "drawing-harness", test))]
    fn place_text_note(&mut self) {}
    /// Deliver the effects: journal, workspace file, toasts, rail.
    fn settle(&mut self, effects: DrawingEffects);
}

/// Run `ask` through its owners, in the order the module contract names.
pub fn resolve<H: DrawingHost + ?Sized>(host: &mut H, mut ask: DrawingChromeAsk, now: Instant) {
    if let Some(selector) = ask
        .readbacks
        .as_mut()
        .and_then(|back| back.alert_target.take())
    {
        host.open_alert_target(selector);
    }
    run_registered(host, &mut ask, now);
    let mut effects = DrawingEffects::default();
    seed_pending(host, &mut ask, &mut effects, now);
    #[cfg(any(feature = "drawing-harness", test))]
    let place_text_note = ask.place_text_note;
    let outcome = {
        let parts = host.parts();
        let mut desk = parts.desk;
        execute::execute(ask, parts.state, parts.presets, &mut desk, parts.alerts)
    };
    if outcome.sync_inline {
        host.sync_inline();
    }
    #[cfg(any(feature = "drawing-harness", test))]
    if place_text_note {
        host.place_text_note();
    }
    effects.absorb(outcome, now);
    host.settle(effects);
}

/// A conversion that runs as its registered capability.
fn run_registered<H: DrawingHost + ?Sized>(host: &mut H, ask: &mut DrawingChromeAsk, now: Instant) {
    use quick_range::ActionUi as _;
    if ask.dismiss_quick_range {
        host.dismiss_quick_range();
    }
    let Some(request) = ask
        .place_quick_range
        .take_if(|placement| !placement.conversion.request().action.arms_placement())
    else {
        return;
    };
    let operation = request.conversion.request();
    let action = operation.action;
    let Some(input) = H::quick_range_input(operation, request.side) else {
        host.parts()
            .state
            .quick_range
            .finish_conversion(request.conversion, PlacementOutcome::InputInvalid);
        tracing::warn!(target:"quantick::control",event_code="QUICK_RANGE_INPUT_INVALID","the quick-range drawing coordinates could not be serialized");
        return;
    };
    let result = host.control_action(action.capability_id(), action.capability_version(), input);
    let outcome = PlacementOutcome::of(result.is_ok());
    let explain = host
        .parts()
        .state
        .quick_range
        .finish_conversion(request.conversion, outcome)
        .explain_refusal;
    if let Err(error) = result {
        tracing::warn!(target:"quantick::control",event_code="QUICK_RANGE_ACTION_REFUSED",action=action.control_id(),code=%error.code,error=%error.message,"the quick-range drawing could not be placed");
        if explain {
            let mut refused = DrawingEffects::default();
            refused.note(QUICK_RANGE_REFUSED, now);
            host.settle(refused);
        }
    }
}

/// A conversion the trader finishes by hand: the range's leg becomes the
/// draft's first anchors and the tool is armed so the next click places
/// the rest through the tool's own placement.
fn seed_pending<H: DrawingHost + ?Sized>(
    host: &mut H,
    ask: &mut DrawingChromeAsk,
    effects: &mut DrawingEffects,
    now: Instant,
) {
    use quick_range::ActionUi as _;
    let Some(request) = ask
        .place_quick_range
        .take_if(|placement| placement.conversion.request().action.arms_placement())
    else {
        return;
    };
    let operation = request.conversion.request().clone();
    let (tab, side) = (operation.context.owner.tab, request.side);
    let points = operation
        .anchors
        .map(|anchor| ChartPoint::at_time(anchor.bar, anchor.price, anchor.time_ms));
    let parts = host.parts();
    let mut desk = parts.desk;
    let presets = desk.presets_of(tab, side).on(&*parts.presets);
    let seeded = DrawingTool::by_id(operation.action.tool_id()).filter(|tool| {
        let opening = presets.new_drawing(*tool);
        desk.seed_draft(tab, side, *tool, &operation.band, &points, opening)
    });
    let readback = parts
        .state
        .quick_range
        .finish_conversion(request.conversion, PlacementOutcome::of(seeded.is_some()));
    effects.arm = seeded.or(effects.arm);
    if readback.explain_refusal {
        effects.note(QUICK_RANGE_REFUSED, now);
    }
}
