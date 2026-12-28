//! The question a lock may ask the trader beside its `warn` or `refuse`, and what
//! became of the ones before.
//!
//! Contract: the prelude passes on only a `question` of the right shape; the
//! numbers and the lengths are [`YesNo::check`]'s to refuse, so a wrong one is a
//! fault here, never one that is silently not asked.

use quantick_plugin_api::notices::{Reply, Tighten, YesNo};
use serde_json::{Value, json};

use super::JsError;
use super::lock::faulted;

/// The answer to an earlier question of the same lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockReply {
    /// The question's own `id`.
    pub id: String,
    pub reply: Reply,
    /// When it was given, as [`super::LockAsk::clock`] writes one.
    pub time: String,
}

/// `replies` as a script reads them in `ask.answers`.
#[must_use]
pub fn replies_json(replies: &[LockReply]) -> Value {
    (replies.iter())
        .map(
            |LockReply { id, reply, time }| json!({ "id": id, "answer": reply.id(), "time": time }),
        )
        .collect()
}

/// The question the prelude passed on.
///
/// # Errors
///
/// Why quantick cannot ask it.
pub(super) fn question(passed: &Value) -> Result<Box<YesNo>, JsError> {
    let text = |key: &str| {
        let text = passed.get(key).and_then(Value::as_str);
        text.unwrap_or_default().trim().to_owned()
    };
    let does = &passed["onYes"];
    let on_yes = if does.get("lockDay").is_some() {
        Tighten::LockDay
    } else {
        Tighten::Pause {
            minutes: whole(&does["pause"], "onYes.pause")?,
        }
    };
    let asks = YesNo {
        by: String::new(),
        id: text("id"),
        text: text("text"),
        seconds: whole(&passed["seconds"], "seconds")?,
        yes: text("yes"),
        no: text("no"),
        on_yes,
    };
    asks.check()
        .map_err(|why| faulted(format!("the lock's {why}")))?;
    Ok(Box::new(asks))
}

fn whole<T: TryFrom<u64>>(number: &Value, key: &str) -> Result<T, JsError> {
    let whole = number.as_u64().and_then(|number| T::try_from(number).ok());
    whole.ok_or_else(|| {
        faulted(format!(
            "the lock's `question.{key}` is {number}, not a whole number it takes"
        ))
    })
}

#[cfg(test)]
#[path = "lock_question_tests.rs"]
mod tests;
