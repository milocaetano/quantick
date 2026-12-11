//! `chart.pane_menu.invoke` and its aliases `chart.price_tag.progress.set`
//! and `chart.price_axis.flip_on_drag.set`,
//! over the chart look owner's port
//! ([`crate::chart_settings::ChartStyleOwner::invoke_pane_menu`]): a choice
//! lands where a click on its row lands.
//!
//! Display preferences with no market-data side effect, docked outside every
//! replay: a replay's control trace never re-runs them.
//!
//! Rate class: a human or an agent changing a preference. Never per trade.
use crate::addressed_pane::AddressedPanePort;
use crate::axis_pane::AxisPane;
use crate::call::{answer, parse};
use crate::chart::ChartPort;
use crate::chart_settings::ChartStyleHost;
use crate::tabs::OpenTabs;
use crate::wire::pane_menu::{PANE_MENU_INVOKE, PaneMenuChoice};
use crate::wire::price_axis_flip::{PRICE_AXIS_FLIP, PriceAxisFlipInput, PriceAxisFlipResult};
use crate::wire::price_tag_progress::{
    PRICE_TAG_PROGRESS, PriceTagProgressInput, PriceTagProgressResult,
};
use quantick_chart_interaction::pane::MenuIntent;
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

/// Dock `chart.pane_menu.invoke` and its aliases.
///
/// # Errors
/// A capability already docked.
pub fn register<H: Aliased + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register_outside_replay(
        spec_descriptor::<PaneMenuChoice, PaneMenuChoice>(&PANE_MENU_INVOKE),
        invoke,
    )?;
    registry.register_outside_replay(
        spec_descriptor::<PriceTagProgressInput, PriceTagProgressResult>(&PRICE_TAG_PROGRESS),
        set_price_tag_progress,
    )?;
    registry.register_outside_replay(
        spec_descriptor::<PriceAxisFlipInput, PriceAxisFlipResult>(&PRICE_AXIS_FLIP),
        set_flip_on_drag,
    )
}

/// What the aliases read their `changed` from, beside the menu door.
pub trait Aliased:
    ChartStyleHost + OpenTabs<Workspace: ChartPort> + AddressedPanePort<Pane: AxisPane>
{
}
impl<H> Aliased for H where
    H: ChartStyleHost + OpenTabs<Workspace: ChartPort> + AddressedPanePort<Pane: AxisPane> + ?Sized
{
}

fn invoke<H: ChartStyleHost + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: PaneMenuChoice = parse(input)?;
    let (tab, pane) = (input.tab_id.get(), input.pane_id.get());
    host.style_owner()
        .invoke_pane_menu(tab, pane, input.choice.clone())?;
    answer(&input)
}

/// The price axis menu's first row, under the id it was published with.
fn set_price_tag_progress<H: Aliased + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: PriceTagProgressInput = parse(input)?;
    let (tab, pane) = (input.tab_id.get(), input.pane_id.get());
    let was_on = host.workspace_reads().price_tag_progress(tab);
    let choice = MenuIntent::SetBarProgress(input.on);
    host.style_owner().invoke_pane_menu(tab, pane, choice)?;
    answer(&input.result(was_on != input.on))
}

/// The price axis menu's "Flip on drag" row, under the id it was published with.
fn set_flip_on_drag<H: Aliased + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: PriceAxisFlipInput = parse(input)?;
    let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
    let was = pane.framing().price_axis_flip_on_drag;
    let (tab, choice) = (input.tab_id.get(), MenuIntent::SetFlipOnDrag(input.on));
    host.style_owner()
        .invoke_pane_menu(tab, input.pane_id.get(), choice)?;
    answer(&input.result(was != Some(input.on)))
}

#[cfg(test)]
#[path = "pane_menu_tests.rs"]
mod tests;
