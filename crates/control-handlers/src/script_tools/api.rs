//! `script.api` at version 2: without a kind a short index, with one that
//! kind's contract, template and steps alone.
//!
//! Version 1 answers the whole contract to a call that names no kind, and an
//! answer that says less under the same version would break who reads it
//! (`docs/control-plane/control-contract.md` §4). So it stays as it was, beside
//! this one, which a call that names no version reaches.

use quantick_control::error::ControlError;
use quantick_control::registry::CapabilityDescriptor;
use quantick_indicators::javascript::{ENTRY_RISK_LOCK, LOCK_TEMPLATE, TEMPLATES};
use quantick_indicators::script_runtime::{bars_contract, lock_contract};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{ApiInput, ScriptRole, Template};
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KindInput {
    /// The kind to write; absent for the list of kinds.
    #[serde(default)]
    pub kind: Option<ScriptRole>,
}

/// One kind of script.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Kind {
    pub kind: ScriptRole,
    /// What it is for, in one line.
    pub what: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KindAnswer {
    /// Every kind when none was asked for, else the one asked for.
    pub kinds: Vec<Kind>,
    /// Every name a script of the kind asked for may call and read, as a
    /// TypeScript declaration file.
    pub contract: Option<String>,
    /// One complete script of that kind, which loads as written.
    pub template: Option<String>,
    /// More complete scripts of that kind; for a lock, one that limits an entry's
    /// risk by the last candles, trims it, refuses it and asks for a pause.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<Template>,
    /// The calls to make next.
    pub steps: Vec<String>,
}

const KINDS: [ScriptRole; 4] = [
    ScriptRole::Indicator,
    ScriptRole::Alarm,
    ScriptRole::Strategy,
    ScriptRole::Lock,
];

const INDEX_STEP: &str = "script.api with one of these kinds, such as {\"kind\": \"lock\"}: its contract, a template that loads as written and the calls that take it from there";
const CHECK: &str = "script.check {source}: runs it over the chart's bars and saves nothing; fix every error it names";
const SAVE: &str = "script.save {name: \"x.js\", source, role}: keeps it, role ";
const ENABLE: &str =
    "script.enable {script: \"x.js\", enabled: true}: arms it, with its repeat rule";
const LIST: &str = "strategy.script.list {}: what is armed";
const ORDERS: &str = "strategy.script.action.set {id, action: \"order\", quantity}: only then its entries are orders; until then it rings";
const LOCK_STEPS: [&str; 5] = [
    "script.save {name: \"x.js\", source, role: \"lock\"}: asks it sample questions, refuses it with the line and the fix when it faults, else keeps it and watches nothing; one that stops only when a fact is not known is kept, and summary names the fact; script.check {source} asks the same, shows each answer, also reads the source for unknown names, and saves nothing",
    "trade.lock.script.watch {script: \"x.js\"} (asset: \"WIN\" for one asset alone): a row, asked from then on about each new or moved entry and each loosened stop, after the order went; until it counts it changes, delays and refuses none",
    "trade.lock.script.answers {}: the rows, and what each answered, or would have",
    "trade.lock.script.count {row: \"x.js\", counts: true}: it counts at once: an order on any account, simulator, demo or real, waits for its answer and a refusal holds it back. A demo or real day is the closes quantick counted for that account today; one made while quantick was not running may be missing. A new text, another asset, an end to counting and a looser input wait for the next session date, always when an agent asks for them and else once today has a trade, a lock or an open position; an input is looser when its looser says so or it names none. waits_until_next_session is true while any change of it waits",
    "trade.lock.script.inputs.set {row: \"x.js\", values: {\"most\": {\"type\": \"float\", \"value\": \"40\"}}}: other values for its inputs, by key, or by title without one; a time as {\"type\": \"str\", \"value\": \"09:30\"}; trade.lock.script.stop {row: \"x.js\"} takes it off",
];

impl ScriptRole {
    const fn what(self) -> &'static str {
        match self {
            Self::Indicator => "draws lines, marks and shapes on a chart, bar by bar",
            Self::Alarm => "an indicator() whose alert() rings when a bar closes",
            Self::Strategy => "a strategy() whose alert() is an entry, once armed for orders",
            Self::Lock => {
                "a lock() asked about one order: nothing, a warning, fewer contracts or a refusal; watched only until trade.lock.script.count has it count, then on every account, simulator, demo and real"
            }
        }
    }

    /// Its contract, its template and the calls that follow.
    fn written_with(self) -> (String, &'static str, Vec<String>) {
        let [(_, indicator), (_, alarm), (_, strategy)] = TEMPLATES;
        let bars = |template, role: &str, then: &[&str]| {
            let saved = format!("{SAVE}{role}");
            let steps = [CHECK, &saved].into_iter().chain(then.iter().copied());
            let steps = steps.map(str::to_owned).collect();
            (bars_contract().to_owned(), template, steps)
        };
        match self {
            Self::Indicator => bars(
                indicator,
                "indicator; attach: true also adds it to the focused chart",
                &[],
            ),
            Self::Alarm => bars(alarm, "alarm", &[ENABLE, LIST]),
            Self::Strategy => bars(strategy, "strategy", &[ENABLE, LIST, ORDERS]),
            Self::Lock => {
                let steps = LOCK_STEPS.map(str::to_owned).to_vec();
                (lock_contract(), LOCK_TEMPLATE, steps)
            }
        }
    }
}

impl<H: ?Sized> Call<H> for KindInput {
    type Input = Self;
    type Answer = KindAnswer;

    const SPEC: CallSpec = <ApiInput as Call<H>>::SPEC;
    const PUBLISH: fn(&mut CapabilityDescriptor) = |descriptor| {
        descriptor.version = 2;
        "Without a kind, answers the kinds of JavaScript a trader's chart runs (indicator, alarm, strategy, lock), one line each. With one, such as {\"kind\": \"lock\"}, answers what that kind may call and read, a template that loads as written, and the calls that take a script from text to running. Changes nothing."
            .clone_into(&mut descriptor.description);
    };

    fn run<A: JournalAccess>(
        input: Self,
        _: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<KindAnswer, ControlError> {
        let line = |kind: ScriptRole| Kind {
            kind,
            what: kind.what().to_owned(),
        };
        let Some(kind) = input.kind else {
            return Ok(KindAnswer {
                kinds: KINDS.map(line).to_vec(),
                contract: None,
                template: None,
                examples: Vec::new(),
                steps: vec![INDEX_STEP.to_owned()],
            });
        };
        let (contract, template, steps) = kind.written_with();
        let examples = (kind == ScriptRole::Lock).then(|| Template {
            role: kind,
            source: ENTRY_RISK_LOCK.to_owned(),
        });
        Ok(KindAnswer {
            kinds: vec![line(kind)],
            contract: Some(contract),
            template: Some(template.to_owned()),
            examples: examples.into_iter().collect(),
            steps,
        })
    }
}
