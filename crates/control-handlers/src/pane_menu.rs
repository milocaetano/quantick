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
//!
//! The choice is the menu's own [`MenuIntent`], whose wire variants are the
//! rows' choices, so a new boolean or select row docks with its variant and
//! no capability, handler or schema file of its own. Behaviour with no menu
//! row is the only reason for a capability of its own. The wire shapes live
//! here because the choice is the menu owner's type, which `wire` may not link.
//!
//! A new variant still changes the published schema's `oneOf`, which the
//! release gate counts as breaking (`docs/control-plane/control-contract.md`
//! §4). So version 1 stays docked as `v0.1.0` published it, the variants
//! added since cut from its schema and refused by its handler, and version 2
//! carries every variant.
use crate::addressed_pane::AddressedPanePort;
use crate::axis_pane::AxisPane;
use crate::call::{answer, parse};
use crate::chart::ChartPort;
use crate::chart_settings::ChartStyleHost;
use crate::tabs::OpenTabs;
use quantick_chart_interaction::pane::MenuIntent;
use quantick_chart_interaction::trade_display::{TradeDisplay, TradeScope};
use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control::{
    registry::{CapabilityDescriptor, IdempotencyPolicy},
    wire::WireU64,
};
use quantick_control_wire::chart::{TradeDisplaySnapshot, TradeScopeSnapshot};

use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS, Spec};
use quantick_control_wire::chart::{MODULE_ID, SCOPE_ID};
use quantick_control_wire::price_axis_flip::{
    PRICE_AXIS_FLIP, PriceAxisFlipInput, PriceAxisFlipResult,
};
use quantick_control_wire::price_tag_progress::{
    PRICE_TAG_PROGRESS, PriceTagProgressInput, PriceTagProgressResult,
};
use quantick_control_wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, snapshot};
use quantick_stores::pane_setting::FLIP_ON_DRAG;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A pane's "Show trades" choice as `chart.summary` reports it.
#[must_use]
pub fn trade_display_snapshot(display: TradeDisplay) -> TradeDisplaySnapshot {
    TradeDisplaySnapshot {
        scope: match display.scope() {
            TradeScope::All => TradeScopeSnapshot::All,
            TradeScope::Session => TradeScopeSnapshot::Session,
            TradeScope::None => TradeScopeSnapshot::None,
        },
        live: display.live,
        replay: display.replay,
        broker: display.broker,
    }
}

/// Dock `chart.pane_menu.invoke` and its aliases.
///
/// # Errors
/// A capability already docked.
pub fn register<H: Aliased + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register_outside_replay(v1_descriptor(), invoke_v1)?;
    registry.register_outside_replay(v2_descriptor(), invoke)?;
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

/// Version 1: the choices `v0.1.0` published, refusing the ones added since.
fn invoke_v1<H: ChartStyleHost + ?Sized, A>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    for (variant, _) in ADDED_SINCE_V1 {
        if input["choice"].get(variant).is_some() {
            return Err(ControlError::invalid_request(format!(
                "{variant} is a version 2 choice of {PANE_MENU_INVOKE_CAPABILITY_ID}; send version 2"
            )));
        }
    }
    invoke(host, access, actor, input)
}

/// The wire variants version 1 leaves out, each with the definition only it
/// uses.
const ADDED_SINCE_V1: &[(&str, &str)] = &[("set_trade_scope", "TradeScope")];

/// Version 1's schema: version 2's without the choices added since.
fn v1_schema(mut schema: Value) -> Value {
    for (variant, definition) in ADDED_SINCE_V1 {
        let defs = &mut schema["$defs"];
        if let Some(one_of) = defs["MenuIntent"]["oneOf"].as_array_mut() {
            one_of.retain(|choice| choice["required"] != serde_json::json!([variant]));
        }
        if let Some(defs) = defs.as_object_mut() {
            defs.remove(*definition);
        }
    }
    schema
}

fn v1_descriptor() -> CapabilityDescriptor {
    let mut descriptor = spec_descriptor::<PaneMenuChoice, PaneMenuChoice>(&PANE_MENU_INVOKE);
    descriptor.description = format!(
        "{} Version 1 refuses set_trade_scope; send version 2 for it.",
        descriptor.description
    );
    descriptor.input_schema = v1_schema(descriptor.input_schema);
    descriptor.output_schema = v1_schema(descriptor.output_schema);
    descriptor
}

fn v2_descriptor() -> CapabilityDescriptor {
    let mut descriptor = spec_descriptor::<PaneMenuChoice, PaneMenuChoice>(&PANE_MENU_INVOKE);
    descriptor.version = PANE_MENU_INVOKE_VERSION;
    descriptor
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
    let id = FLIP_ON_DRAG.id.to_owned();
    let (tab, choice) = (
        input.tab_id.get(),
        MenuIntent::SetPaneSwitch { id, on: input.on },
    );
    host.style_owner()
        .invoke_pane_menu(tab, input.pane_id.get(), choice)?;
    answer(&input.result(was != Some(input.on)))
}

pub const PANE_MENU_INVOKE_CAPABILITY_ID: &str = "chart.pane_menu.invoke";
/// The version that carries every choice; version 1 stays docked beside it.
pub const PANE_MENU_INVOKE_VERSION: u32 = 2;
/// The refusal for a pane the tab does not hold.
pub const UNKNOWN_PANE: &str = "the call names an unknown pane on the requested tab";
/// The refusal for a choice whose owner the pane lacks, before it changes anything.
pub const NO_OWNER: &str = "the pane has no owner for this choice, such as an unregistered switch id or a tape row on a pane without a tape";

/// The call and its answer: the answer repeats the choice once it applied.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaneMenuChoice {
    /// The tab, as `chart.summary` lists it.
    pub tab_id: WireU64,
    /// A pane on that tab, as `chart.summary` lists it.
    pub pane_id: WireU64,
    /// The row's choice, the value a click on it would set.
    pub choice: MenuIntent,
}

pub const PANE_MENU_INVOKE: Spec = Spec {
    id: PANE_MENU_INVOKE_CAPABILITY_ID,
    module: MODULE_ID,
    title: "Choose a row of a chart pane's menu",
    description: "Applies one check or select row of the addressed pane's canvas or axis menus through the same path a click takes: set_price_inverted, set_pane_switch (a registered switch id such as `flip_on_drag` and `on`; set_flip_on_drag stays accepted for that switch; an unregistered id is refused as having no owner), set_bar_progress (kept for the pane's market), set_ignore_flow_opening and set_lane_window (`auto` or a duration such as `90s`; both refused on a pane without a tape), lock_mark and set_trade_scope (`all`, `session` or `none`: which closed trades the pane marks; its sources are the switches `trades_live`, `trades_replay` and `trades_broker`). Each names the value to set, so repeating it is harmless. Read the row back where its owner reports it: chart.summary panes[].viewport.price_axis_inverted and price_axis_flip_on_drag, panes[].price_tag_progress, panes[].viewport.tape.window_ms and panes[].viewport.trades; orderflow.bubbles tabs[].panes[].opening_scale; trade.lock.mark.read. Unknown tab or pane, an unknown choice and malformed input are refused before anything changes. Layer rows use layers.visibility.set and Save drawing chart.drawings.autosave.set, which writes durably before it answers.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable tab and pane IDs name the pane before anything changes, and every choice names the value it sets, so a repeat changes nothing.",
    ),
    posture: DURABLE,
    pagination: None,
};

pub const READBACKS: &[Readback] = &[snapshot(
    PANE_MENU_INVOKE_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    SCOPE_ID,
    "panes[].viewport.price_axis_inverted",
    "the addressed pane reports the inverted scale the choice set",
    &[
        EVERY_OPTIONAL_TEST,
        "the_price_tag_progress_call_switches_the_market_and_reads_it_back",
    ],
)
.replays(
    PANE_MENU_INVOKE_VERSION,
    Expect::Moves,
    r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "choice": {"set_price_inverted": true}}"#,
)];

/// The documents this module publishes, as `(file name, schema)`.
#[must_use]
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    let (v1, v2) = (v1_descriptor(), v2_descriptor());
    vec![
        (
            "chart-pane-menu-invoke-input-v1.schema.json",
            v1.input_schema,
        ),
        (
            "chart-pane-menu-invoke-result-v1.schema.json",
            v1.output_schema,
        ),
        (
            "chart-pane-menu-invoke-input-v2.schema.json",
            v2.input_schema,
        ),
        (
            "chart-pane-menu-invoke-result-v2.schema.json",
            v2.output_schema,
        ),
    ]
}

#[cfg(test)]
#[path = "pane_menu_tests.rs"]
mod tests;
