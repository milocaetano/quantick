use super::*;
use crate::plugin_api::{Entry, Route};

/// A gate that answers what a test wants, or crashes without one.
#[derive(Debug)]
pub struct Fake {
    contract: u32,
    answer: Option<Result<Answer, Failure>>,
}

/// Each way a gate fails, with what the trader reads of it.
pub fn failing() -> [(Fake, &'static str); 5] {
    let fake = |contract, answer| Fake { contract, answer };
    [
        (
            fake(CONTRACT, Some(Err(Failure::Missing))),
            "this version of Quantick does not have it",
        ),
        (fake(CONTRACT, None), "it stopped working"),
        (
            fake(CONTRACT, Some(Err(Failure::Late))),
            "it did not answer in time",
        ),
        (
            fake(CONTRACT - 1, Some(Ok(Answer::Pass))),
            "it was made for another version of Quantick",
        ),
        (
            fake(CONTRACT, Some(Ok(Answer::Refuse(reason(""))))),
            "its answer makes no sense",
        ),
    ]
}

impl OrderGate for Fake {
    fn contract(&self) -> u32 {
        self.contract
    }

    fn judge(&self, _: &Question<'_>) -> Result<Answer, Failure> {
        self.answer.clone().expect("this gate crashes")
    }
}

fn reason(sentence: &str) -> Reason {
    Reason {
        rule: Rule {
            id: "fake",
            name: "fake",
        },
        sentence: sentence.to_owned(),
        question: None,
    }
}

fn trim(to: i64) -> Answer {
    Answer::Trim {
        to: Decimal::from(to),
        note: reason("smaller"),
    }
}

#[test]
fn only_an_answer_that_fits_the_question_is_taken() {
    // Four contracts, of which one closes what is open.
    let entry = Entry {
        quantity: Decimal::from(4),
        reducing: Decimal::ONE,
        held: Decimal::ZERO,
        exposure: Decimal::from(3),
        stop_points: None,
    };
    let stop = Ask::LooserStop {
        entry,
        farthest: None,
        own: Decimal::ZERO,
    };
    let entry = Ask::Entry(entry);
    let nonsense = Err(Failure::Nonsense);
    let given = |answer: &Answer| Some(Ok(answer.clone()));
    let rows = [
        (
            "pass",
            entry,
            CONTRACT,
            given(&Answer::Pass),
            Ok(Answer::Pass),
        ),
        ("trim", entry, CONTRACT, given(&trim(2)), Ok(trim(2))),
        (
            "trim to the close it is",
            entry,
            CONTRACT,
            given(&trim(1)),
            Ok(trim(1)),
        ),
        (
            "trim to nothing",
            entry,
            CONTRACT,
            given(&trim(0)),
            nonsense.clone(),
        ),
        (
            "trim below zero",
            entry,
            CONTRACT,
            given(&trim(-1)),
            nonsense.clone(),
        ),
        (
            "trim to all of it",
            entry,
            CONTRACT,
            given(&trim(4)),
            nonsense.clone(),
        ),
        (
            "trim to more",
            entry,
            CONTRACT,
            given(&trim(9)),
            nonsense.clone(),
        ),
        (
            "trim with no order",
            Ask::Standing,
            CONTRACT,
            given(&trim(2)),
            nonsense.clone(),
        ),
        (
            "trim of a stop",
            stop,
            CONTRACT,
            given(&trim(2)),
            nonsense.clone(),
        ),
        (
            "refuse in no words",
            entry,
            CONTRACT,
            given(&Answer::Refuse(reason(" "))),
            nonsense.clone(),
        ),
        (
            "warn in no words",
            stop,
            CONTRACT,
            given(&Answer::Warn(reason(""))),
            nonsense,
        ),
        (
            "late",
            entry,
            CONTRACT,
            Some(Err(Failure::Late)),
            Err(Failure::Late),
        ),
        ("crash", entry, CONTRACT, None, Err(Failure::Crashed)),
        (
            "older",
            entry,
            CONTRACT - 1,
            given(&Answer::Pass),
            Err(Failure::WrongVersion),
        ),
        (
            "newer",
            entry,
            CONTRACT + 1,
            None,
            Err(Failure::WrongVersion),
        ),
    ];
    for (name, ask_of, contract, answer, expected) in rows {
        let question = Question {
            route: Route::Sim,
            asset: "WIN",
            ask: ask_of,
        };
        let gate = Fake { contract, answer };
        assert_eq!(ask(&gate, &question), expected, "{name}");
    }
}
