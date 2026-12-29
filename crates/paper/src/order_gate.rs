//! Quantick's side of [`OrderGate`]: ask, and take only an answer that fits.
//!
//! Contract: a gate that was written for another contract is not asked, a crash
//! inside one ends the question and not quantick, and an answer that does not fit
//! what was asked is none. What an order is told then is [`NoAnswer`]; whether it
//! is refused is `trading_lock/required.rs`'s to say.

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
    checked(question.ask, || {
        if gate.contract() != CONTRACT {
            return Err(Failure::WrongVersion);
        }
        gate.judge(question)
    })
}

/// What `judge` answers `ask`, once it fits.
///
/// # Errors
///
/// Why there is no answer to go by.
pub(crate) fn checked(
    ask: Ask,
    judge: impl FnOnce() -> Result<Answer, Failure>,
) -> Result<Answer, Failure> {
    // A gate only reads: a crash leaves nothing of it half written.
    let answer = catch_unwind(AssertUnwindSafe(judge)).map_err(|_| Failure::Crashed)??;
    if fits(&answer, ask) {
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
    let asks = reason.question.as_deref();
    !reason.sentence.trim().is_empty() && asks.is_none_or(|asks| asks.check().is_ok())
}

/// Why a lock that should be on has no answer to go by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoAnswer {
    /// Its rules file is damaged or gone; `copy` of the last rules is kept.
    Rules { copy: bool },
    /// Today's losses and locks are not known: `lost`, or a file of theirs may
    /// still read.
    Day { lost: bool },
    /// It was asked and failed, or this build does not have it.
    Gate(Failure),
}

impl NoAnswer {
    /// What is wrong and what to do about it, as the trader reads it.
    const fn words(self) -> [&'static str; 2] {
        match self {
            Self::Rules { copy: true } => [
                "its rules file cannot be read",
                "Press Restore last rules, or save the rules in the lock settings",
            ],
            Self::Rules { copy: false } => [
                "its rules file cannot be read",
                "Save the rules again in the lock settings",
            ],
            Self::Day { lost: true } => [
                "today's rules, losses or locks were lost with their files",
                "Entries come back tomorrow",
            ],
            Self::Day { lost: false } => [
                "a file with today's losses and locks does not read yet",
                "Quantick tries again every few seconds; if it stays, close Quantick and move that file elsewhere, and entries come back tomorrow",
            ],
            Self::Gate(Failure::Missing) => [
                "this version of Quantick does not have it",
                "Start the version that has it, or save the rules in the lock settings; after a trade today that starts tomorrow",
            ],
            Self::Gate(Failure::Crashed) => [
                "it stopped working",
                "Restart Quantick; if it stops again, switch the rules off in the lock settings; after a trade today that starts tomorrow",
            ],
            Self::Gate(Failure::Late) => [
                "it did not answer in time",
                "Press again; if it stays, restart Quantick",
            ],
            Self::Gate(Failure::WrongVersion) => [
                "it was made for another version of Quantick",
                "Update it, or switch the rules off in the lock settings; after a trade today that starts tomorrow",
            ],
            Self::Gate(Failure::Nonsense) => [
                "its answer makes no sense",
                "Press again; if it stays, switch the rules off in the lock settings; after a trade today that starts tomorrow",
            ],
        }
    }

    /// The refusal of an entry.
    #[must_use]
    pub fn of_entry(self) -> Reason {
        self.refusal("no new entries; closing and reducing work")
    }

    /// The refusal of a stop moved away or taken off.
    #[must_use]
    pub fn of_stop(self) -> Reason {
        self.refusal("the stop stays where it is; closing and moving it closer work")
    }

    fn refusal(self, what: &str) -> Reason {
        let [wrong, remedy] = self.words();
        Reason {
            rule: NO_ANSWER,
            sentence: format!("your trading lock should be on, but {wrong} - {what}. {remedy}"),
            question: None,
        }
    }
}

#[cfg(test)]
#[path = "order_gate_tests.rs"]
pub(crate) mod tests;
