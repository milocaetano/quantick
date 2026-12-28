//! Quantick's side of [`OrderGate`]: ask, and take only an answer that fits.
//!
//! Contract: a gate that was written for another contract is not asked, a crash
//! inside one ends the question and not quantick, and an answer that does not fit
//! what was asked is none.

use std::panic::{AssertUnwindSafe, catch_unwind};

use rust_decimal::Decimal;

use crate::plugin_api::{Answer, Ask, CONTRACT, Failure, OrderGate, Question, Reason, Rule};

/// The rule a refusal stands on when the lock gave no answer.
pub const NO_ANSWER: Rule = Rule {
    id: "no_answer",
    name: "lock that must answer",
};

/// What `gate` answers `question`.
///
/// # Errors
///
/// Why there is no answer to go by.
pub(crate) fn ask(gate: &dyn OrderGate, question: &Question<'_>) -> Result<Answer, Failure> {
    // A gate only reads: a crash leaves nothing of it half written.
    let answer = catch_unwind(AssertUnwindSafe(|| {
        if gate.contract() != CONTRACT {
            return Err(Failure::WrongVersion);
        }
        gate.judge(question)
    }))
    .map_err(|_| Failure::Crashed)??;
    if fits(&answer, question.ask) {
        Ok(answer)
    } else {
        Err(Failure::Nonsense)
    }
}

/// Whether `answer` can be acted on as an answer to `ask`.
fn fits(answer: &Answer, ask: Ask) -> bool {
    match answer {
        Answer::Pass => true,
        Answer::Warn(reason) | Answer::Refuse(reason) => says(reason),
        Answer::Trim { to, note } => {
            let Ask::Entry(entry) = ask else {
                return false;
            };
            says(note) && *to > Decimal::ZERO && *to < entry.quantity && *to >= entry.reducing
        }
    }
}

fn says(reason: &Reason) -> bool {
    !reason.sentence.trim().is_empty()
}

/// The refusal of an order whose question failed.
pub(crate) fn refusal(failure: Failure) -> Reason {
    let why = match failure {
        Failure::Missing => "this version of Quantick does not have it",
        Failure::Crashed => "it stopped working",
        Failure::Late => "it did not answer in time",
        Failure::WrongVersion => "it was made for another version of Quantick",
        Failure::Nonsense => "its answer makes no sense",
    };
    Reason {
        rule: NO_ANSWER,
        sentence: format!("your trading lock cannot answer: {why} - no new entries, closing works"),
    }
}

#[cfg(test)]
#[path = "order_gate_tests.rs"]
mod tests;
