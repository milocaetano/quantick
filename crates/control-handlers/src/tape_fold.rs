//! `orderflow.tape.fold.set` over the pane owner's narrow port: the view by the
//! side it closes. No rule of its own: every word is allowed from every view, and
//! repeating one changes nothing.
use crate::addressed_pane::AddressedPanePort;
use crate::call::parse;
use crate::wire::tape_fold::{TAPE_FOLD, TapeFold, TapeFoldInput, TapeFoldResult};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

/// The fold capability's narrow port on the pane.
pub trait TapeFoldPort {
    /// Show the view `fold` names, refusing a pane without an order-flow
    /// view; answers whether it changed.
    fn set_tape_fold(&mut self, fold: TapeFold) -> Result<bool, ControlError>;
    /// Keep the asset's market-closed setting; answers whether it changed.
    fn set_tape_market_fold(&mut self, enabled: bool) -> Result<bool, ControlError>;
}

pub fn register<H: AddressedPanePort<Pane: TapeFoldPort> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<TapeFoldInput, TapeFoldResult>(&TAPE_FOLD),
        set,
    )?;
    crate::tape_market_fold::register(registry)
}

fn set<H: AddressedPanePort<Pane: TapeFoldPort> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: TapeFoldInput = parse(&input)?;
    answer(host.addressed_pane(input.tab_id, input.pane_id)?, input)
}

fn answer<P: TapeFoldPort + ?Sized>(
    pane: &mut P,
    input: TapeFoldInput,
) -> Result<Value, ControlError> {
    let changed = pane.set_tape_fold(input.fold)?;
    crate::call::answer(&input.result(changed))
}

#[cfg(test)]
#[path = "tape_fold_tests.rs"]
mod tape_fold_tests;
