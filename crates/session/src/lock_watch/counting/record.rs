//! A decision as `lock-decisions.jsonl` keeps it.

use std::sync::Arc;

use quantick_indicators::javascript::{JsError, LockAnswer, replies_json};
use quantick_paper::plugin_api::Answer;
use quantick_paper::plugin_api::notices::YesNo;
use quantick_stores::lock_decisions::{Decision, LockSaid};
use serde_json::{Map, Value, json};

use super::{Counted, Decided, Outcome};

impl Decided {
    /// This decision as a row of the file.
    #[must_use]
    pub fn row(&self) -> Decision {
        let mut reads: Vec<_> = (self.locks.iter())
            .filter_map(|counted| counted.lock.loaded.as_ref().ok())
            .flat_map(|(declaration, _)| declaration.reads.iter().cloned())
            .collect();
        // The one that reads most stands first, and for the others.
        reads.sort_by(|a, b| (&a.timeframe, b.bars).cmp(&(&b.timeframe, a.bars)));
        reads.dedup_by(|a, b| a.timeframe == b.timeframe);
        let mut question = self.ask.to_json(&reads);
        let bars = question["bars"].take();
        if let Some(question) = question.as_object_mut() {
            question.remove("bars");
        }
        Decision {
            utc_ms: self.utc_ms,
            replay: self.replay,
            question,
            bars,
            locks: self.locks.iter().map(said).collect(),
            outcome: json!({
                "route": self.route.id(),
                "answer": together(&self.answer),
                "order": order(&self.outcome),
            }),
        }
    }
}

fn said(counted: &Counted) -> LockSaid {
    let Counted {
        lock,
        inputs,
        answer,
        spent,
        replies,
    } = counted;
    let (inputs, reads) = match &lock.loaded {
        Ok((declaration, _)) => {
            let read = |read: &quantick_indicators::javascript::BarsRead| {
                (read.timeframe.clone(), json!(read.bars))
            };
            let reads: Map<_, _> = declaration.reads.iter().map(read).collect();
            let inputs = inputs.as_ref();
            let inputs = inputs.map_or(Value::Null, |inputs| declaration.inputs_json(inputs));
            (inputs, Value::Object(reads))
        }
        Err(_) => (Value::Null, Value::Null),
    };
    LockSaid {
        script: lock.saved.id.clone(),
        source: Arc::clone(&lock.source),
        inputs,
        reads,
        answers: replies_json(replies),
        answer: one(answer),
        took_us: spent.map(|spent| u64::try_from(spent.as_micros()).unwrap_or(u64::MAX)),
    }
}

fn one(answer: &Result<LockAnswer, JsError>) -> Value {
    match answer {
        Ok(LockAnswer::Nothing) => json!({ "says": "nothing" }),
        Ok(LockAnswer::Warn(reason, asks)) => {
            with_question(json!({ "says": "warn", "reason": reason }), asks.as_deref())
        }
        Ok(LockAnswer::Trim { quantity, reason }) => {
            json!({ "says": "trim", "quantity": quantity.normalize().to_string(), "reason": reason })
        }
        Ok(LockAnswer::Refuse(reason, asks)) => with_question(
            json!({ "says": "refuse", "reason": reason }),
            asks.as_deref(),
        ),
        Err(fault) => json!({ "says": "fault", "code": fault.code, "reason": fault.to_string() }),
    }
}

fn with_question(mut said: Value, asks: Option<&YesNo>) -> Value {
    if let Some(asks) = asks {
        said["question"] = json!({
            "id": asks.id, "text": asks.text, "on_yes": asks.on_yes.to_string(),
        });
    }
    said
}

fn together(answer: &Answer) -> Value {
    match answer {
        Answer::Pass => json!({ "says": "nothing" }),
        Answer::Warn(warning) => json!({ "says": "warn", "reason": warning.sentence }),
        Answer::Trim { to, note } => {
            json!({ "says": "trim", "quantity": to.normalize().to_string(), "reason": note.sentence })
        }
        Answer::Refuse(refusal) => json!({ "says": "refuse", "reason": refusal.sentence }),
    }
}

fn order(outcome: &Outcome) -> Value {
    match outcome {
        Outcome::Refused => json!({ "became": "refused" }),
        Outcome::RefusedAfter(reason) => {
            json!({ "became": "refused_by_trading_lock", "reason": reason })
        }
        Outcome::NotSent => json!({ "became": "not_sent" }),
        Outcome::Sent(quantity) => {
            json!({ "became": "sent", "quantity": quantity.normalize().to_string() })
        }
        Outcome::Rejected(quantity, reason) => json!({
            "became": "rejected",
            "quantity": quantity.normalize().to_string(),
            "reason": reason,
        }),
    }
}
