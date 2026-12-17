//! A contract the venue no longer lists, and the configured roll off it.
//!
//! The feed names the missing contract as data; this decides what the tab
//! does about it. A hand gets the roll offered ahead of Reconnect and Reload.
//! A tab restored from a saved workspace rolls itself off the contract it was
//! restored on, and along the chain while each next contract is unlisted too,
//! so a desk saved on an expired contract opens on the live one. Either way
//! the roll is [`super::apply`], the same act the palette and
//! `feed.contract.roll` run, refused by the same rule and journaled under the
//! same event kind.
pub use quantick_sources::recovery::{AutoRoll, RollOffer, rolled_sentence as unlisted_toast};

use super::MarketError;
use super::{RollRefusal, apply, resolve};
use crate::JournalAccess;
use crate::feed_source::SourceSwitchRefusal;
use crate::market_tab::{MarketTab as _, MarketTabHost, market};
use crate::workspace_book::Journal;
use quantick_control::wire::WireU64;
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::contract_roll::{CONTRACT_ROLL_EVENT_KIND, ContractRollResult};
use quantick_control_wire::recovery::RECOVERY_MODULE_ID;
use serde_json::{Value, json};

/// The journal's `trigger` for a roll the notice's Roll button asked for.
pub const PRESSED_TRIGGER: &str = "notice_roll";
/// The journal's `trigger` for a roll a restored tab made by itself.
pub const AUTOMATIC_TRIGGER: &str = "workspace_restore";
/// The journal's `trigger` for a `feed.contract.roll` call off a contract the
/// feed reports unlisted: the notice's roll, asked for by a caller.
pub const CAPABILITY_TRIGGER: &str = "capability";

/// The roll tab `index` can make off `missing`: the configured next contract,
/// or why it cannot roll right now. `None` when nothing changes from a plain
/// notice — the tab shows another contract, is a recording, or has no
/// offered successor.
pub fn unlisted_roll<H: MarketTabHost + ?Sized>(
    host: &H,
    index: usize,
    missing: &str,
) -> Option<Result<String, RollRefusal>> {
    let current = market(host, index)?;
    if current.symbol != missing {
        return None;
    }
    match resolve(host, index, &current.feed_id, missing, current.replay) {
        Ok(next) => Some(Ok(next)),
        Err(refusal @ (RollRefusal::PaperNotFlat | RollRefusal::GestureInFlight)) => {
            Some(Err(refusal))
        }
        Err(RollRefusal::Replay | RollRefusal::NotConfigured | RollRefusal::TargetNotOffered) => {
            None
        }
    }
}

/// The roll the notice of tab `index` offers, read from its own report.
pub fn notice_roll<H: MarketTabHost + ?Sized>(
    host: &H,
    index: usize,
) -> Option<Result<String, RollRefusal>> {
    unlisted_roll(host, index, &host.open_tab(index)?.unlisted()?)
}

/// Tab `index`'s roll memory; `None` when the tab is gone.
fn roll_memory<H: MarketTabHost + ?Sized>(host: &mut H, index: usize) -> Option<&mut AutoRoll> {
    Some(host.market_tab_mut(index)?.tab.roll_memory())
}

/// What a restored tab says, once, when its roll has to wait.
#[must_use]
pub fn waiting_toast(from: &str, reason: &str) -> String {
    format!("{from} is no longer listed; the roll waits: {reason}")
}

/// What the trader reads when the switch a roll ran did not land.
#[must_use]
pub fn switch_failed_toast(to: &str) -> String {
    MarketError::SwitchFailed { to: to.to_owned() }.to_string()
}

/// What the trader reads when the tab's source owner refused the switch to
/// `to`: [`switch_failed_toast`] and the owner's reason.
#[must_use]
pub fn refused_switch_toast(to: &str, refusal: SourceSwitchRefusal) -> String {
    MarketError::SwitchRefused {
        to: to.to_owned(),
        refusal,
    }
    .to_string()
}

/// What one settle did: the words for the trader, and the rolls for the
/// journal.
#[derive(Debug, Default, PartialEq)]
pub struct Settled {
    /// One toast per roll, refused press, or refusal a restored tab waits on.
    pub notes: Vec<String>,
    /// One `feed.contract.rolled` payload per roll.
    pub rolls: Vec<Value>,
}

impl Settled {
    /// Nothing to say and nothing to journal.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.rolls.is_empty()
    }

    /// Journal each roll as `feed.contract.rolled` under the actor `journal`
    /// names — a window with no journal journals nothing — and answer the
    /// toasts.
    pub fn journal<A: JournalAccess>(self, journal: Journal<'_, A>) -> Vec<String> {
        if let Some((access, actor)) = journal {
            for payload in self.rolls {
                access.record_event(NewEvent::by(
                    RECOVERY_MODULE_ID,
                    CONTRACT_ROLL_EVENT_KIND,
                    actor,
                    payload,
                ));
            }
        }
        self.notes
    }
}

/// The notice's Roll button on tab `index`: roll to `target` if it is still
/// the roll the notice offers. Answers the toast and the journal payload.
///
/// # Errors
/// The refusal, a notice that no longer offers `target`, or a switch that did
/// not land.
pub fn roll_from_notice<H: MarketTabHost + ?Sized>(
    host: &mut H,
    index: usize,
    target: &str,
) -> Result<(String, Value), MarketError> {
    let missing = host.open_tab(index).and_then(|tab| tab.unlisted());
    let missing = missing.ok_or(MarketError::NoUnlistedContract)?;
    match unlisted_roll(host, index, &missing) {
        Some(Ok(next)) if next == target => {}
        Some(Err(refusal)) => return Err(MarketError::Roll(refusal)),
        _ => {
            return Err(MarketError::RollNotOnOffer {
                target: target.to_owned(),
            });
        }
    }
    let payload = roll_off(host, index, &missing, target, PRESSED_TRIGGER)?;
    Ok((unlisted_toast(&missing, target), payload))
}

/// Settle every tab: record the roll each one offers, run a pressed Roll,
/// then roll every tab armed for the contract its feed reports unlisted onto
/// the configured next one. A refused automatic roll decides nothing: it runs
/// on the settle after its refusal clears, and says the refusal once.
pub fn settle_auto_rolls<H: MarketTabHost + ?Sized>(host: &mut H) -> Settled {
    let mut settled = Settled::default();
    for index in 0..host.tab_count() {
        settle_tab(host, index, &mut settled);
    }
    settled
}

fn settle_tab<H: MarketTabHost + ?Sized>(
    host: &mut H,
    index: usize,
    settled: &mut Settled,
) -> Option<()> {
    let missing = host.open_tab(index).and_then(|tab| tab.unlisted());
    let roll = missing
        .as_deref()
        .and_then(|missing| unlisted_roll(host, index, missing));
    let offer = missing
        .clone()
        .zip(roll.clone())
        .map(|(from, to)| RollOffer {
            from,
            to: to.map_err(RollRefusal::reason),
        });
    roll_memory(host, index)?.set_offer(offer);
    if let Some(target) = roll_memory(host, index)?.take_press() {
        match roll_from_notice(host, index, &target) {
            Ok((note, payload)) => {
                settled.notes.push(note);
                settled.rolls.push(payload);
            }
            Err(refusal) => settled.notes.push(refusal.to_string()),
        }
        return Some(());
    }
    let missing = missing?;
    if !roll_memory(host, index)?.armed_for(&missing) {
        return None;
    }
    match roll? {
        Ok(next) => match roll_off(host, index, &missing, &next, AUTOMATIC_TRIGGER) {
            Ok(payload) => {
                settled.notes.push(unlisted_toast(&missing, &next));
                settled.rolls.push(payload);
            }
            // Said once: the licence ends, and the roll stays on offer.
            Err(toast) => {
                roll_memory(host, index)?.disarm();
                settled.notes.push(toast.to_string());
            }
        },
        Err(refusal) => {
            if roll_memory(host, index)?.refusal_is_news(refusal.reason()) {
                settled
                    .notes
                    .push(waiting_toast(&missing, refusal.reason()));
            }
        }
    }
    Some(())
}

/// Roll tab `index` off `from` onto `to`, leaving the attach that follows the
/// explanation, and answer the journal payload: `feed.contract.roll`'s result
/// and what asked for it. The toast [`apply`] answers when the switch did not
/// land, and then the roll memory is as it was: nothing decided, no licence
/// moved, the offer kept. The caller resolved `to` first, so the feed
/// offers it and the carry [`apply`] makes before the switch runs only where
/// the switch can land.
pub(super) fn roll_off<H: MarketTabHost + ?Sized>(
    host: &mut H,
    index: usize,
    from: &str,
    to: &str,
    trigger: &str,
) -> Result<Value, MarketError> {
    let gone = || MarketError::SwitchFailed { to: to.to_owned() };
    // The attach inside the switch reads the roll, so it is staged first and
    // put back when the switch does not land.
    let before = roll_memory(host, index).ok_or_else(gone)?.clone();
    roll_memory(host, index)
        .ok_or_else(gone)?
        .rolling(from, to, trigger == AUTOMATIC_TRIGGER);
    let landed = apply(host, index, to).and_then(|carried| {
        let now = market(host, index).filter(|now| now.symbol == to);
        Ok((carried, now.ok_or_else(gone)?))
    });
    let (carried, selected) = match landed {
        Ok(landed) => landed,
        Err(toast) => {
            if let Some(memory) = roll_memory(host, index) {
                *memory = before;
            }
            return Err(toast);
        }
    };
    let result = ContractRollResult {
        tab_id: WireU64::new(host.tab_id_at(index)),
        feed_id: selected.feed_id,
        symbol: selected.symbol,
        from_symbol: from.to_owned(),
        changed: true,
        drawings_carried: carried as u64,
    };
    Ok(json!({ "contract_roll": result, "trigger": trigger }))
}
