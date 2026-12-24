//! The contract roll, one rule for the toolbar and the control plane.
//!
//! A roll is a source switch that keeps the tab's marks: the same mutation as
//! the selectors, after the drawings were copied to the contract they are
//! about to be looked up under. The next contract is only ever the config's.
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::feed_source::SourceSwitchRefusal;
use crate::{
    market_tab::{
        MarketTab as _, MarketTabHost, feed_offers, market, next_contract, switch_market,
    },
    tabs::{tab_closed, tab_index},
};
use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::contract_roll::{
    CONTRACT_ROLL, CONTRACT_ROLL_EVENT_KIND, ContractRollInput, ContractRollResult,
    FROM_SYMBOL_PRECONDITION, LIVE_SOURCE_PRECONDITION, NO_GESTURE_PRECONDITION,
    PAPER_FLAT_PRECONDITION, ROLL_CONFIGURED_PRECONDITION, TARGET_OFFERED_PRECONDITION,
};
use quantick_control_wire::recovery::RECOVERY_MODULE_ID;
use quantick_operability::{Mapping, Source, UiBehaviour};
use serde_json::{Value, json};

mod error;
pub use error::MarketError;
pub(crate) use error::UNAVAILABLE;
mod unlisted;
pub use unlisted::{
    AUTOMATIC_TRIGGER, AutoRoll, CAPABILITY_TRIGGER, PRESSED_TRIGGER, RollOffer, Settled,
    notice_roll, refused_switch_toast, roll_from_notice, settle_auto_rolls, unlisted_roll,
    unlisted_toast, waiting_toast,
};

/// Why a tab cannot roll right now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RollRefusal {
    Replay,
    NotConfigured,
    TargetNotOffered,
    PaperNotFlat,
    GestureInFlight,
}

impl RollRefusal {
    /// Every refusal, for reading one back from its sentence.
    const ALL: [Self; 5] = [
        Self::Replay,
        Self::NotConfigured,
        Self::TargetNotOffered,
        Self::PaperNotFlat,
        Self::GestureInFlight,
    ];

    /// The sentence the trader and the caller both read.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::Replay => "A recorded session has no next contract",
            Self::NotConfigured => "The feed config names no contract after this one",
            Self::TargetNotOffered => "The feed does not offer the configured next contract",
            Self::PaperNotFlat => "Close the paper position and cancel working orders first",
            Self::GestureInFlight => "Finish the drawing gesture first",
        }
    }

    /// The precondition a call fails on: the stable code a client branches on.
    #[must_use]
    pub const fn precondition(self) -> &'static str {
        match self {
            Self::Replay => LIVE_SOURCE_PRECONDITION,
            Self::NotConfigured => ROLL_CONFIGURED_PRECONDITION,
            Self::TargetNotOffered => TARGET_OFFERED_PRECONDITION,
            Self::PaperNotFlat => PAPER_FLAT_PRECONDITION,
            Self::GestureInFlight => NO_GESTURE_PRECONDITION,
        }
    }

    /// The refusal [`Self::reason`] words as `reason`, read back from a roll
    /// offer that kept only the sentence.
    #[must_use]
    pub fn from_reason(reason: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|refusal| refusal.reason() == reason)
    }
}

impl From<RollRefusal> for ControlError {
    fn from(refusal: RollRefusal) -> Self {
        let next_step = match refusal {
            RollRefusal::Replay => "close the recorded session and roll the live tab",
            RollRefusal::NotConfigured => {
                "name the next contract in the feed config (contract_rolls)"
            }
            RollRefusal::TargetNotOffered => {
                "offer the next contract on this feed (symbols) or add it in Open market"
            }
            RollRefusal::PaperNotFlat => {
                "close the paper position and cancel working orders, then roll"
            }
            RollRefusal::GestureInFlight => "finish the drawing gesture, then roll",
        };
        crate::bubble_scale::refused_precondition(
            refusal.precondition(),
            refusal.reason(),
            next_step,
        )
    }
}

/// The contract the tab at `index` would roll to, or why it cannot.
pub fn target<H: MarketTabHost + ?Sized>(
    host: &H,
    index: usize,
) -> Option<Result<String, RollRefusal>> {
    let current = market(host, index)?;
    Some(resolve(
        host,
        index,
        &current.feed_id,
        &current.symbol,
        current.replay,
    ))
}

fn resolve<H: MarketTabHost + ?Sized>(
    host: &H,
    index: usize,
    feed_id: &str,
    symbol: &str,
    replay: bool,
) -> Result<String, RollRefusal> {
    if replay {
        return Err(RollRefusal::Replay);
    }
    let next = next_contract(host.config(), feed_id, symbol).ok_or(RollRefusal::NotConfigured)?;
    if !feed_offers(host.config(), feed_id, Some(&next)) {
        return Err(RollRefusal::TargetNotOffered);
    }
    let tab = host.open_tab(index);
    if tab.is_some_and(|tab| tab.paper_open() || tab.leave_block().is_some()) {
        return Err(RollRefusal::PaperNotFlat);
    }
    if host.drawing_gesture_on(feed_id, symbol, &next) {
        return Err(RollRefusal::GestureInFlight);
    }
    Ok(next)
}

/// Roll the tab at `index` to `next`, which [`target`] answered. How many
/// drawings the new contract gained. The copy runs first, as the switch
/// looks the marks up under `next`, and is not undone on a refusal: a second
/// copy adds nothing, so a retry duplicates no drawing.
///
/// # Errors
/// [`MarketError::SwitchRefused`] with the source owner's reason, or
/// [`MarketError::SwitchFailed`] when the tab is gone.
pub fn apply<H: MarketTabHost + ?Sized>(
    host: &mut H,
    index: usize,
    next: &str,
) -> Result<usize, MarketError> {
    let failed = || MarketError::SwitchFailed {
        to: next.to_owned(),
    };
    let current = market(host, index).ok_or_else(failed)?;
    let carried = host.carry_market_drawings(&current.feed_id, &current.symbol, next);
    let outcome = switch_market(host, index, &current.feed_id, next).ok_or_else(failed)?;
    match SourceSwitchRefusal::of(outcome) {
        Some(refusal) => Err(MarketError::SwitchRefused {
            to: next.to_owned(),
            refusal,
        }),
        None => Ok(carried),
    }
}

/// The roll the switch palette offers the active tab: the configured target,
/// and why it is greyed when it is. `None` when there is nothing to offer.
pub fn offer<H: MarketTabHost + ?Sized>(host: &H) -> Option<(String, Option<&'static str>)> {
    let index = host.active_tab_index();
    let current = market(host, index)?;
    if current.replay {
        return None;
    }
    let next = next_contract(host.config(), &current.feed_id, &current.symbol)?;
    let refusal = resolve(host, index, &current.feed_id, &current.symbol, false)
        .err()
        .map(RollRefusal::reason);
    Some((next, refusal))
}

/// Dock the capability.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: MarketTabHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<ContractRollInput, H, A>(registry)
}

/// `feed.contract.roll`: roll one tab to its next configured contract. It
/// journals in `run`, as a retry that changed nothing journals nothing.
impl<H: MarketTabHost + ?Sized> Call<H> for ContractRollInput {
    type Input = Self;
    type Answer = ContractRollResult;
    const SPEC: CallSpec = CallSpec::traced(CONTRACT_ROLL);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<ContractRollResult, ControlError> {
        roll(input, host, cx.access, cx.actor)
    }
}

fn roll<H: MarketTabHost + ?Sized, A: JournalAccess>(
    input: ContractRollInput,
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
) -> Result<ContractRollResult, ControlError> {
    let index = tab_index(host, Some(input.tab_id))?;
    let current = market(host, index).ok_or_else(tab_closed)?;
    if current.replay {
        return Err(RollRefusal::Replay.into());
    }
    if current.symbol != input.from_symbol {
        // A dropped answer's retry finds the tab on the target already, and so
        // does a call after a hand switch. The copy adds nothing to the first
        // and gives the second its marks.
        if next_contract(host.config(), &current.feed_id, &input.from_symbol).as_ref()
            != Some(&current.symbol)
        {
            return Err(crate::bubble_scale::refused_precondition(
                FROM_SYMBOL_PRECONDITION,
                "The tab no longer shows from_symbol",
                "read active_symbol in feed.status and name it as from_symbol",
            ));
        }
        if host.drawing_gesture_on(&current.feed_id, &input.from_symbol, &current.symbol) {
            return Err(RollRefusal::GestureInFlight.into());
        }
        let carried =
            host.carry_market_drawings(&current.feed_id, &input.from_symbol, &current.symbol);
        return Ok(ContractRollResult {
            tab_id: input.tab_id,
            feed_id: current.feed_id,
            symbol: current.symbol,
            from_symbol: input.from_symbol,
            changed: false,
            drawings_carried: carried as u64,
        });
    }
    let next = resolve(host, index, &current.feed_id, &current.symbol, false)?;
    // Off a contract the feed reports unlisted, the roll is the notice's Roll
    // under the caller's name: the attach explains it, and the journal says
    // what asked for it.
    if host
        .open_tab(index)
        .and_then(|tab| tab.unlisted())
        .as_deref()
        == Some(current.symbol.as_str())
    {
        let payload = unlisted::roll_off(host, index, &current.symbol, &next, CAPABILITY_TRIGGER)
            .map_err(crate::invalid)?;
        let result = serde_json::from_value(payload["contract_roll"].clone())
            .map_err(|error| crate::invalid(error.to_string()))?;
        journal(access, actor, payload);
        return Ok(result);
    }
    let carried = apply(host, index, &next).map_err(crate::invalid)?;
    let selected = market(host, index).ok_or_else(tab_closed)?;
    let result = ContractRollResult {
        tab_id: input.tab_id,
        feed_id: selected.feed_id,
        symbol: selected.symbol,
        from_symbol: input.from_symbol,
        changed: true,
        drawings_carried: carried as u64,
    };
    journal(access, actor, json!({ "contract_roll": result }));
    Ok(result)
}

fn journal<A: JournalAccess>(access: &mut A, actor: &ActorContext, payload: Value) {
    access.record_event(NewEvent::by(
        RECOVERY_MODULE_ID,
        CONTRACT_ROLL_EVENT_KIND,
        actor,
        payload,
    ));
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "tab.market.roll",
    title: "Roll the active tab to its next configured contract",
    reach: "the toolbar's market button, then the roll row of the palette in switch mode; \
                the feed notice popup's Roll button on a contract the venue no longer lists, \
                and the same Roll beside the status word and on the empty chart",
    keys: &[
        (
            Source::Authored,
            "the roll row is drawn from the headless market list, not an action enum",
        ),
        (Source::NoticeAction, "Roll"),
    ],
    mapping: Mapping::Capabilities(&["feed.contract.roll"]),
}];

#[cfg(test)]
mod tests;
