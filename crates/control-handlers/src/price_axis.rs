//! `chart.price_axis.set` and `chart.tape_view.set`: named price and tape
//! framing on the addressed pane ([`crate::axis_pane::AxisPane`]), over the
//! same pane state as their gestures.
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_wire::price_axis::{PRICE_AXIS, PriceAxisInput, PriceAxisResult};
use quantick_control_wire::tape_view::{TAPE_VIEW, TapeViewInput, TapeViewResult};
use quantick_operability::{Mapping, Source, UiBehaviour};

use crate::addressed_pane::AddressedPanePort;
use crate::axis_pane::AxisPane;
use crate::invalid;
use quantick_control_host::actions::ActionRegistry;

const NO_NATIVE_TAPE: &str = "the pane draws no native tape";

/// Dock `chart.price_axis.set` and `chart.tape_view.set`.
///
/// # Errors
/// A capability already docked.
pub fn register<H: AddressedPanePort<Pane: AxisPane> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<PriceAxis, H, A>(registry)?;
    dock_call::<TapeView, H, A>(registry)
}

/// `chart.price_axis.set`: frame the price range or fit it again.
pub struct PriceAxis;

impl<H: AddressedPanePort<Pane: AxisPane> + ?Sized> Call<H> for PriceAxis {
    type Input = PriceAxisInput;
    type Answer = PriceAxisResult;
    const SPEC: CallSpec = CallSpec::traced(PRICE_AXIS);

    fn run<A: JournalAccess>(
        input: PriceAxisInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<PriceAxisResult, ControlError> {
        let range = input.mode.range()?;
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        match range {
            Some((low, high)) => pane.frame_price_range(low, high),
            None => pane.fit_prices(),
        }
        Ok(PriceAxisResult {
            tab_id: input.tab_id,
            pane_id: input.pane_id,
            viewport: pane.framing(),
        })
    }
}

/// `chart.tape_view.set`: the window first, so a past end is clamped against
/// the window it shows.
pub struct TapeView;

impl<H: AddressedPanePort<Pane: AxisPane> + ?Sized> Call<H> for TapeView {
    type Input = TapeViewInput;
    type Answer = TapeViewResult;
    const SPEC: CallSpec = CallSpec::traced(TAPE_VIEW);

    fn run<A: JournalAccess>(
        input: TapeViewInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TapeViewResult, ControlError> {
        let (end, window) = input.request()?;
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        let tape = pane.native_tape().ok_or_else(|| invalid(NO_NATIVE_TAPE))?;
        if let Some(window) = window {
            tape.move_tape_window(window, input.file);
        }
        if let Some(end) = end {
            tape.move_tape_end(end);
        }
        let tape = tape.tape_frame().ok_or_else(|| invalid("no native tape"))?;
        Ok(TapeViewResult {
            tab_id: input.tab_id,
            pane_id: input.pane_id,
            tape,
        })
    }
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "chart.pan",
        title: "Drag the chart horizontally through history",
        reach: "horizontal primary drag on the canvas",
        keys: &[(
            Source::Authored,
            "a pointer drag the canvas handles directly; no registry names it",
        )],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::PendingCapability,
            reason: "`chart.window.read` reports the visible time window; no capability pans that \
             window. Price framing has its own capability below. Tracked in issue 401",
        },
    },
    UiBehaviour {
        id: "chart.price_axis.set",
        title: "Set a pane's price range or resume automatic fitting",
        reach: "drag or wheel on the price axis; double-click it to reset",
        keys: &[(
            Source::Authored,
            "price-axis gestures update the pane's PriceView directly",
        )],
        mapping: Mapping::Capabilities(&["chart.price_axis.set"]),
    },
    UiBehaviour {
        id: "chart.price_tag.progress.set",
        title: "Show or hide the forming bar's progress on the last-price tag",
        reach: "the price axis menu's first row, per market",
        keys: &[(
            Source::Authored,
            "a checkbox in the price axis context menu, not an entry in an action enum",
        )],
        mapping: Mapping::Capabilities(&["chart.price_tag.progress.set"]),
    },
    UiBehaviour {
        id: "chart.price_axis.flip_on_drag.set",
        title: "Let a pane's price-axis drag flip the chart, or only zoom",
        reach: "the price axis menu's Flip on drag row, per pane",
        keys: &[(
            Source::Authored,
            "a checkbox in the price axis context menu, not an entry in an action enum",
        )],
        mapping: Mapping::Capabilities(&["chart.price_axis.flip_on_drag.set"]),
    },
    UiBehaviour {
        id: "chart.lock_mark.set",
        title: "Draw the trading lock's price-axis marks as ticks or dashed lines, with or without break-even",
        reach: "the price axis menu's day-lock section, while a mark stands",
        keys: &[(
            Source::Authored,
            "rows in the price axis context menu, not an entry in an action enum",
        )],
        mapping: Mapping::Capabilities(&["session.lock_mark.set"]),
    },
];

#[cfg(test)]
#[path = "price_axis_tests.rs"]
mod tests;
