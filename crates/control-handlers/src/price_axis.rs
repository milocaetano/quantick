//! `chart.price_axis.set` and `chart.tape_view.set`: named price and tape
//! framing on the addressed pane ([`crate::axis_pane::AxisPane`]), over the
//! same pane state as their gestures. `chart.price_axis.open.set` and its
//! `set_all` open and close the axis itself, landing where a click on the axis
//! menu's row lands ([`crate::chart_settings::ChartStyleOwner::invoke_pane_menu`]).
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_chart_interaction::pane::MenuIntent;
use quantick_control::wire::wire_usize;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_wire::price_axis::{
    PRICE_AXIS, PRICE_AXIS_OPEN, PRICE_AXIS_OPEN_ALL, PriceAxisInput, PriceAxisOpenAllInput,
    PriceAxisOpenAllResult, PriceAxisOpenInput, PriceAxisOpenResult, PriceAxisResult,
};
use quantick_control_wire::tape_view::{TAPE_VIEW, TapeViewInput, TapeViewResult};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_stores::pane_setting;

use crate::addressed_pane::AddressedPanePort;
use crate::axis_pane::AxisPane;
use crate::chart::{ChartTab, visit_chart_panes};
use crate::chart_settings::ChartLook;
use crate::invalid;
use crate::lend::Lend;
use crate::pane_menu::Aliased;
use crate::tabs::OpenTabs;
use quantick_control_host::actions::ActionRegistry;

const NO_NATIVE_TAPE: &str = "the pane draws no native tape";

/// Dock `chart.price_axis.set`, `chart.tape_view.set` and the two calls that
/// open and close a price axis.
///
/// # Errors
/// A capability already docked.
pub fn register<H: Aliased + OpenTabs<Tab: ChartTab> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<PriceAxis, H, A>(registry)?;
    dock_call::<TapeView, H, A>(registry)?;
    dock_call::<PriceAxisOpen, H, A>(registry)?;
    dock_call::<PriceAxisOpenAll, H, A>(registry)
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

/// Choose the axis menu's "Price axis" row on pane `pane` of tab `tab`.
fn choose_open<H: Lend<ChartLook> + ?Sized>(
    host: &mut H,
    (tab, pane): (u64, u64),
    open: bool,
) -> Result<(), ControlError> {
    let id = pane_setting::PRICE_AXIS.id.to_owned();
    let choice = MenuIntent::SetPaneSwitch { id, on: open };
    Lend::<ChartLook>::lend(host).invoke_pane_menu(tab, pane, choice)
}

/// `chart.price_axis.open.set`: open or close one pane's axis.
pub struct PriceAxisOpen;

impl<H: Aliased + ?Sized> Call<H> for PriceAxisOpen {
    type Input = PriceAxisOpenInput;
    type Answer = PriceAxisOpenResult;
    const SPEC: CallSpec = CallSpec::untraced(PRICE_AXIS_OPEN);

    fn run<A: JournalAccess>(
        input: PriceAxisOpenInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<PriceAxisOpenResult, ControlError> {
        let PriceAxisOpenInput {
            tab_id,
            pane_id,
            open,
        } = input;
        let stood = host.addressed_pane(tab_id, pane_id)?.framing();
        choose_open(host, (tab_id.get(), pane_id.get()), open)?;
        Ok(PriceAxisOpenResult {
            tab_id,
            pane_id,
            open,
            changed: stood.price_axis_open != Some(open),
        })
    }
}

/// `chart.price_axis.open.set_all`: open or close every pane's axis.
pub struct PriceAxisOpenAll;

impl<H: Aliased + OpenTabs<Tab: ChartTab> + ?Sized> Call<H> for PriceAxisOpenAll {
    type Input = PriceAxisOpenAllInput;
    type Answer = PriceAxisOpenAllResult;
    const SPEC: CallSpec = CallSpec::untraced(PRICE_AXIS_OPEN_ALL);

    fn run<A: JournalAccess>(
        PriceAxisOpenAllInput { open }: PriceAxisOpenAllInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<PriceAxisOpenAllResult, ControlError> {
        let (mut panes, mut moving) = (0, Vec::new());
        visit_chart_panes(host, &mut |entry, _| {
            panes += 1;
            if entry.pane.viewport().price_axis_open != Some(open) {
                moving.push((entry.tab_id, entry.pane.pane_id()));
            }
        });
        for &address in &moving {
            choose_open(host, address, open)?;
        }
        Ok(PriceAxisOpenAllResult {
            open,
            panes: wire_usize(panes),
            changed: wire_usize(moving.len()),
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
        id: "chart.price_axis.open.set",
        title: "Close a pane's price axis to a ruler strip, or open it again",
        reach: "the price axis menu's Price axis row, per pane; double-click the strip to open it",
        keys: &[(
            Source::Authored,
            "a checkbox in the price axis context menu and a gesture on the strip, not an entry in an action enum",
        )],
        mapping: Mapping::Capabilities(&["chart.price_axis.open.set"]),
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
