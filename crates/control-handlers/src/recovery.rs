//! The cockpit tier's recovery capabilities: getting a stalled feed back.
//!
//! Both call the same `Tab` method the button in the chart's offline corner
//! calls, through [`crate::market_tab::MarketTab::recover`]. That is the point rather than a
//! tidiness preference — a capability with its own copy of "start the feed
//! over" would drift from the one a click takes, and the drift would be an
//! assistant and a trader disagreeing about what just happened to the
//! timeline they are both looking at.
//!
//! The pair is deliberately two capabilities rather than one with a flag,
//! because they differ in what a client has to read before calling: `reload`
//! is irreversible, carries the `timeline_rebuilt` risk flag, and needs a
//! permission of its own that is off until the trader ticks it. A single call
//! whose cost depended on its input could not answer that question in its
//! descriptor, and the answer is the whole reason the trader is offered a
//! choice at all.

use crate::call::parse;
use quantick_control::{
    envelope::ActorContext, error::ControlError, registry::RegistryError, wire::WireU64,
};
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::recovery::{
    RECONNECT, RECONNECT_CAPABILITY_ID, RECOVERY_MODULE_ID, RELOAD, RELOAD_CAPABILITY_ID,
    RELOAD_EVENT_KIND, RecoveryInput, RecoveryResult,
};
use quantick_sources::recovery::Recovery;
use serde_json::{Value, json};

use crate::market_tab::MarketTabHost;
use crate::notify::NotifyAccess;
use crate::tabs::{tab_closed, tab_index};
use crate::workspace_book::Journal;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;

/// The capability a recovery control calls.
///
/// The scene names it beside the button, so an operator reading the screen
/// can invoke exactly what a click invokes. One mapping, beside the
/// registrations it names — a second copy would be a string that goes stale
/// the day either ID changes.
#[must_use]
pub const fn capability_id(recovery: Recovery) -> &'static str {
    match recovery {
        Recovery::Reconnect => RECONNECT_CAPABILITY_ID,
        Recovery::Reload => RELOAD_CAPABILITY_ID,
    }
}

/// Dock both recovery capabilities. A reload that rebuilt a timeline
/// journals through the access the notify handlers journal through.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: MarketTabHost + ?Sized,
    A: NotifyAccess,
{
    registry.register(
        spec_descriptor::<RecoveryInput, RecoveryResult>(&RECONNECT),
        reconnect,
    )?;
    registry.register(
        spec_descriptor::<RecoveryInput, RecoveryResult>(&RELOAD),
        reload,
    )?;
    Ok(())
}

fn reconnect<H: MarketTabHost + ?Sized, A>(
    app: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    encode(&recover(app, input, Recovery::Reconnect)?)
}

/// A reload that respawned threw the tab's timeline away, its paper position
/// and armed strategies with it, so who did it goes on the record.
fn reload<H: MarketTabHost + ?Sized, A: NotifyAccess>(
    app: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let recovered = recover(app, input, Recovery::Reload)?;
    let result = encode(&recovered)?;
    journal_reload(Some((access, actor)), &recovered).for_each(drop);
    Ok(result)
}

/// Journal one reload under the actor `journal` names (a window with no
/// journal journals nothing): `feed.timeline.rebuilt` when it respawned, and
/// nothing when it had nothing to respawn, since that changed nothing. The
/// window's own Reload and the call leave the same record. Answers no toast,
/// as the window's hand call expects notes.
pub fn journal_reload<A: NotifyAccess>(
    journal: Journal<'_, A>,
    result: &RecoveryResult,
) -> std::iter::Empty<String> {
    if let Some((access, actor)) = journal
        && result.respawned
    {
        let payload = json!({ "feed_reload": result });
        access.record_event(NewEvent::by(
            RECOVERY_MODULE_ID,
            RELOAD_EVENT_KIND,
            actor,
            payload,
        ));
    }
    std::iter::empty()
}

/// What a reload of tab `tab_id` showing `symbol` did: a respawn threw the
/// timeline away, one with nothing to respawn kept it.
#[must_use]
pub fn reloaded(tab_id: u64, symbol: String, respawned: bool) -> RecoveryResult {
    RecoveryResult {
        tab_id: WireU64::new(tab_id),
        symbol,
        respawned,
        timeline_kept: !respawned,
    }
}

fn encode(result: &RecoveryResult) -> Result<Value, ControlError> {
    serde_json::to_value(result).map_err(|error| {
        ControlError::invalid_request(format!("the recovery result could not be encoded: {error}"))
    })
}

/// The shared body. `recovery` picks which of the tab's two methods runs;
/// nothing else differs, so the two capabilities can never drift apart in
/// anything but the act they name.
fn recover<H: MarketTabHost + ?Sized>(
    app: &mut H,
    input: &Value,
    recovery: Recovery,
) -> Result<RecoveryResult, ControlError> {
    let input: RecoveryInput = parse(input)?;
    let index = tab_index(app, input.tab_id)?;
    let tab_id = app.tab_id_at(index);
    // Asked of the tab rather than inferred from one of its fields, and
    // reported rather than refused — "there was nothing to recover" is a true
    // and useful answer, and an error would read as "the call is broken" —
    // but reported from what actually happened, never from what was asked
    // for.
    let lent = app.market_tab_mut(index).ok_or_else(tab_closed)?;
    let recovered = lent.tab.recover(lent.config, recovery);
    let mut result = reloaded(tab_id, recovered.symbol, recovered.respawned);
    result.timeline_kept |= recovery == Recovery::Reconnect;
    Ok(result)
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod recovery_tests;
