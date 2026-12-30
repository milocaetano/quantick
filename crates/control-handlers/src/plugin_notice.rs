//! `plugin.notice.read` and `plugin.notice.answer`: what a lock script says and
//! asks on the strip at the top of the active chart, and the trader's answer.
//!
//! Which message and question stand, and for how long, is
//! `quantick_session::lock_notices`'; what a yes does is the trading lock's. A yes
//! only takes something away from the trader, so an agent holding his grant may
//! answer too.

use quantick_control::error::ControlError;
use quantick_control::registry::{EffectPersistence, IdempotencyPolicy, RegistryError};
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::authority::{
    PLUGIN_MODULE_ID, Posture, READ, Spec, TRADE_PERMISSION_ID,
};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::plugin_notice::{
    ANSWER_CAPABILITY_ID, ANSWERED_EVENT_KIND, READ_CAPABILITY_ID,
};
use quantick_paper::plugin_api::notices::{Level, Reply};
use quantick_session::lock_notices::LockNotices;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::invalid;
use crate::lend::Lend;
use crate::trade::{Paper, TRADE, no_chart_open};

/// A pause and a lock are kept with the day. The question is gone once answered,
/// so a repeat is refused and changes nothing.
const ANSWER: Posture = Posture {
    persistence: EffectPersistence::Durable,
    idempotency: IdempotencyPolicy::Optional,
    ..TRADE
};

/// Takes nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoticeReadInput {}

/// What the strip shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NoticeView {
    /// Absent while nothing was said in the last seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<NoticeMessage>,
    /// Absent while nothing is asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<NoticeQuestion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NoticeMessage {
    pub text: String,
    /// `info`, `warn` or `block`.
    pub level: String,
    /// How often it was said in a row.
    pub times: u32,
    /// When it was last said, UTC milliseconds.
    pub at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NoticeQuestion {
    /// What `plugin.notice.answer` names.
    pub id: String,
    /// The file name of the lock script that asks.
    pub lock: String,
    pub text: String,
    /// The two buttons.
    pub yes: String,
    pub no: String,
    /// What a yes does, on the account the chart trades.
    pub on_yes: String,
    /// Then it counts as a no.
    pub seconds_left: u64,
}

impl NoticeView {
    fn of(notices: &LockNotices) -> Self {
        Self {
            message: notices.message().map(|said| NoticeMessage {
                text: said.message.text.clone(),
                level: match said.message.level {
                    Level::Info => "info",
                    Level::Warn => "warn",
                    Level::Block => "block",
                }
                .to_owned(),
                times: said.times,
                at_ms: said.at_ms,
            }),
            question: notices
                .question()
                .map(|(asks, seconds_left)| NoticeQuestion {
                    id: asks.id.clone(),
                    lock: asks.by.clone(),
                    text: asks.text.clone(),
                    yes: asks.yes.clone(),
                    no: asks.no.clone(),
                    on_yes: asks.on_yes.to_string(),
                    seconds_left,
                }),
        }
    }
}

impl<H: Lend<Paper> + ?Sized> Call<H> for NoticeReadInput {
    type Input = Self;
    type Answer = NoticeView;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: READ_CAPABILITY_ID,
            module: PLUGIN_MODULE_ID,
            title: "Read what a lock script says and asks",
            description: "Reads the strip at the top of the active chart: the sentence a counting lock script said of its last order, for eight seconds, and the question it asks the trader beside it, with the seconds left. The order is already decided, and no answer sends one. plugin.notice.answer answers the question. Changes nothing.",
            permissions: &["observe", "observe.paper", "observe.user_text"],
            stale_input_safety: None,
            posture: READ,
            pagination: None,
        },
        event: None,
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        _input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<NoticeView, ControlError> {
        let owner = host.lend();
        let desk = owner.active_desk().ok_or_else(no_chart_open)?;
        Ok(NoticeView::of(desk.lock_notices()))
    }
}

/// The two buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoticeAnswer {
    Yes,
    No,
}

/// The answer to the question that stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoticeAnswerInput {
    /// The question's `id`, as `plugin.notice.read` gives it.
    pub id: String,
    pub answer: NoticeAnswer,
}

/// The strip's button: `yes` or no to the question `id`.
#[must_use]
pub fn answer(id: &str, yes: bool) -> Invoke {
    let input = NoticeAnswerInput {
        id: id.to_owned(),
        answer: if yes {
            NoticeAnswer::Yes
        } else {
            NoticeAnswer::No
        },
    };
    Invoke::new(CommandId::new(ANSWER_CAPABILITY_ID), &input)
}

impl<H: Lend<Paper> + ?Sized> Call<H> for NoticeAnswerInput {
    type Input = Self;
    type Answer = NoticeView;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: ANSWER_CAPABILITY_ID,
            module: PLUGIN_MODULE_ID,
            title: "Answer a lock script's question",
            description: "Answers the question a lock script asks on the active chart (plugin.notice.read), as its two buttons do. A yes does at once what on_yes says, on the account the chart trades, or on a recording being played its own day: no new entries for some minutes, or until tomorrow, in warn mode too; closing, reducing and cancelling still go. It is kept with the day, so a restart keeps it, and nothing ends it sooner. A no changes nothing, as does no answer in time. The order asked about was decided before, and no answer sends it. The script reads the answer in its next question. Refused when no such question stands. Answers what is left on the strip.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The call names the question by its id; one that ran out or was answered is refused and changes nothing.",
            ),
            posture: ANSWER,
            pagination: None,
        },
        event: Some(ANSWERED_EVENT_KIND),
        replay: ReplayTrace::AgentsOnly,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<NoticeView, ControlError> {
        let mut owner = host.lend();
        let desk = owner.active_desk_mut().ok_or_else(no_chart_open)?;
        let reply = match input.answer {
            NoticeAnswer::Yes => Reply::Yes,
            NoticeAnswer::No => Reply::No,
        };
        desk.answer_lock_question(&input.id, reply)
            .map_err(invalid)?;
        Ok(NoticeView::of(desk.lock_notices()))
    }

    fn entry(asked: Value, _answer: &Value) -> Value {
        json!({ "asked": asked })
    }
}

/// Dock the read and the answer.
///
/// # Errors
///
/// The capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Paper> + ?Sized,
    A: JournalAccess,
{
    dock_call::<NoticeReadInput, _, _>(registry)?;
    dock_call::<NoticeAnswerInput, _, _>(registry)
}

#[cfg(test)]
#[path = "plugin_notice_tests.rs"]
mod tests;
