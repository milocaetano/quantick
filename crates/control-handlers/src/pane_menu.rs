//! `chart.pane_menu.invoke` and its alias `chart.price_tag.progress.set`,
//! over the chart look owner's port
//! ([`crate::chart_settings::ChartStyleOwner::invoke_pane_menu`]): a choice
//! lands where a click on its row lands.
//!
//! Display preferences with no market-data side effect, docked outside every
//! replay: a replay's control trace never re-runs them.
//!
//! Rate class: a human or an agent changing a preference. Never per trade.
use crate::call::{answer, parse};
use crate::chart::ChartPort;
use crate::chart_settings::ChartStyleHost;
use crate::tabs::OpenTabs;
use crate::wire::pane_menu::{PANE_MENU_INVOKE, PaneMenuChoice};
use crate::wire::price_tag_progress::{
    PRICE_TAG_PROGRESS, PriceTagProgressInput, PriceTagProgressResult,
};
use quantick_chart_interaction::pane::MenuIntent;
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

/// Dock `chart.pane_menu.invoke` and `chart.price_tag.progress.set`.
///
/// # Errors
/// A capability already docked.
pub fn register<H: ChartStyleHost + OpenTabs<Workspace: ChartPort> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register_outside_replay(
        spec_descriptor::<PaneMenuChoice, PaneMenuChoice>(&PANE_MENU_INVOKE),
        invoke,
    )?;
    registry.register_outside_replay(
        spec_descriptor::<PriceTagProgressInput, PriceTagProgressResult>(&PRICE_TAG_PROGRESS),
        set_price_tag_progress,
    )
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
fn set_price_tag_progress<H: ChartStyleHost + OpenTabs<Workspace: ChartPort> + ?Sized, A>(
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

#[cfg(test)]
#[path = "pane_menu_tests.rs"]
mod tests;
