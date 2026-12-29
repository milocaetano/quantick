//! `trade.lock.list`: every lock over the chart in view in one list, the
//! trading lock's rules and the lock scripts.
//!
//! The window builds the rows (`quantick_ui_model::lock_list`), so a list on
//! screen and this read say the same; here are their shape and the call.

use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{READ, Spec, TRADE_MODULE_ID};
use quantick_control_wire::lock_script::LockFile;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use crate::trade::no_chart_open;

pub const LIST_CAPABILITY_ID: &str = "trade.lock.list";

/// The list's family: a call borrows nothing, it is lent the rows.
pub struct LockLists;

impl Family for LockLists {
    type Lent<'a> = LockList;
}

/// Takes nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LockListInput {}

/// The locks over the chart in view.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LockList {
    /// Where the next order on the chart goes: `sim`, `demo` or `real`. A
    /// script counts on `sim` only. `None` with no chart open, which the call
    /// refuses rather than answer an empty list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The chart plays a recording: this is that recording's own day.
    pub replay: bool,
    /// What the trading lock says to every entry there now: a rule, the trader's
    /// own lock or pause, or the kill switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standing: Option<Said>,
    /// Why the saved list of scripts was not used, when it was not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list_problem: Option<String>,
    /// The rules, in the Discipline window's order, then the scripts.
    pub locks: Vec<ListedLock>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LockKind {
    /// Set with `trade.lock.set`.
    Rule,
    /// Set with the `trade.lock.script` calls.
    Script,
}

/// Which orders a lock holds back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Counts {
    /// None: switched off, or no longer listed.
    Off,
    /// None: it only says what it would have answered.
    Watches,
    /// None: the rules' mode lets the order go and warns, on every account.
    Warns,
    /// The simulator's, live or on a recording.
    Simulator,
    /// Those of SIM, DEMO and REAL.
    EveryAccount,
}

/// One rule or script.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListedLock {
    pub kind: LockKind,
    /// The rule's id, or the file name the script is watched under.
    pub id: String,
    /// As the trader reads it: the script's title, its file name while it does
    /// not load.
    pub name: String,
    /// The asset it is for; absent for every asset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    pub counts_today: Counts,
    /// From the next session date.
    pub counts_next: Counts,
    pub settings: Vec<Setting>,
    /// An edited text of the script waits for the next session date.
    pub text_waits: bool,
    /// Whether the script's file still holds the text in use; absent for a rule.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<LockFile>,
    /// What it says of any entry now; absent for a rule that is off, or that is
    /// not the one in `standing` while there is one, and for a script that is
    /// asked only about an order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<Said>,
    /// What a script answered about the last order on such a chart, live or a
    /// recording, since the app started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<Said>,
    /// Why it cannot answer, or not in full.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// One number or switch of a lock; one waits when its two values differ.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Setting {
    /// What the call that sets it names it.
    pub name: String,
    pub title: String,
    /// The asset with a value of its own; absent for the common one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The value in force; absent while the text in force has no such input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub today: Option<String>,
    /// From the next session date; absent when the lock has none then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Word {
    /// It holds nothing back.
    Allows,
    Warns,
    /// It lets a smaller order go.
    Trims,
    Refuses,
    /// It failed; one that counts refuses new entries then.
    NoAnswer,
}

/// What a lock says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Said {
    pub word: Word,
    /// Its sentence, or for a rule how the day stands; may be empty.
    pub text: String,
    /// When it was asked about the order, UTC milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<i64>,
}

impl<H: Lend<LockLists> + ?Sized> Call<H> for LockListInput {
    type Input = Self;
    type Answer = LockList;

    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: LIST_CAPABILITY_ID,
        module: TRADE_MODULE_ID,
        title: "List every lock",
        description: "Reads every lock over the active chart in one list, each in the same shape: the trading lock's rules, on or off, and every lock script that is watched, counts today or no longer loads. Each says what it is set to, today and from the next session date, for which asset, whether it counts and on which accounts, what it says now, what it answered last, and why it cannot answer when it cannot. trade.lock.read has the day's numbers of each account, trade.lock.script.answers each answer with its question. Refused with no chart open. Changes nothing.",
        permissions: &["observe", "observe.paper", "observe.user_text"],
        stale_input_safety: None,
        posture: READ,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        _: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LockList, ControlError> {
        let list = host.lend();
        match list.account {
            Some(_) => Ok(list),
            None => Err(no_chart_open()),
        }
    }
}

/// Dock the read.
///
/// # Errors
///
/// The capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<LockLists> + ?Sized,
    A: JournalAccess,
{
    dock_call::<LockListInput, _, _>(registry)
}

#[cfg(test)]
#[path = "lock_list_tests.rs"]
mod tests;
