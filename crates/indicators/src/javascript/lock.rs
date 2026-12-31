//! A `lock()` script: asked about one order, it answers nothing, warn, trim or
//! refuse.
//!
//! # Contract
//!
//! - **Loading asks nothing.** It reads the title, the inputs and the bars the
//!   lock names, and never calls its function.
//! - **No memory.** Every question runs on an engine that ran nothing before:
//!   the script is loaded again for each, and so is one that faulted. The same
//!   question gives the same answer, whatever was asked in between.
//!   [`LockScript::prepare`] does that load ahead, off the order's path.
//! - **A fact the host does not know says why** ([`Missing`]), never 0 or an
//!   empty list. Using it unchecked stops the script, so it is a fault and
//!   never an order let go. Fewer bars than the lock asked for are such a fact.
//! - **A field the question does not have stops the script** too, naming the
//!   nearest one it has, so a misspelt name never reads as nothing to say.
//! - **Prices and quantities are decimal text**, as a strategy's position is.
//! - **What stands against any entry** ([`LockScript::stands`]) is asked without
//!   an order, only of a lock that declares `standing`. The names it read come
//!   with the answer, so the next look runs nothing while those facts are the
//!   same.
//! - **Anything else it answers is a fault** ([`JsError`]): the host decides
//!   what a fault does to the order.
//! - **One limit for all the locks asked about an order** ([`ask_together`]):
//!   they work at the same time, so one that is stuck takes no time from the
//!   others, and an answer that is late is a fault, never an order let go.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use quantick_engine::bar_registry::{fmt_time_interval, parse_time_interval};
use quantick_engine::{Bar, Side};
use quantick_plugin_api::notices::YesNo;
use rust_decimal::Decimal;
use serde_json::{Map, Value, json};

use super::lock_question::{LockReply, question, replies_json};
use super::{
    BAR_FUEL, JsError, LIMITS, WINDOW_BARS, error, input_details, input_json, input_spec,
    inputs_json, start, wrap,
};
use crate::input::{InputDetails, InputSpec, InputValue};
use crate::script_runtime::{Script, ScriptFault, ScriptRuntime};

/// The code of a `lock()` loaded where a script over bars is taken.
pub const JS_LOCK: &str = "JS_LOCK";
/// The code of a lock whose `bars` name something else.
pub(super) const JS_LOCK_READS: &str = "JS_LOCK_READS";
/// The code of an answer that is none of the four.
pub(super) const JS_LOCK_ANSWER: &str = "JS_LOCK_ANSWER";

const ASK: &str = "__quantickAsk";

/// The most real time the locks asked about one order may take, however many
/// they are.
pub const QUESTION_LIMIT: Duration = Duration::from_millis(30);

/// The most closes of a day a question carries. A longer day's are not known:
/// a part of them would read as the whole day.
pub const DAY_CLOSES: usize = 200;

/// The most characters of a reason kept; the rest is cut, with an ellipsis.
const REASON_CHARS: usize = 200;

/// The most characters of a fault's message kept.
const FAULT_CHARS: usize = 500;

/// Why a fact is not known, in the words the script reads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Missing(String);

impl Missing {
    /// `why` completes "is not known: ".
    #[must_use]
    pub fn new(why: impl Into<String>) -> Self {
        let why = why.into();
        // Empty text would read as false where a script checks for it.
        Self(if why.trim().is_empty() {
            "no reason was given".to_owned()
        } else {
            why
        })
    }
}

/// A fact of the question, or why it is not known.
pub type Fact<T> = Result<T, Missing>;

/// What the order does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskKind {
    /// A new order.
    Entry,
    /// A resting order given another price.
    Reprice,
    /// The stop of the open position moved away or taken off.
    PositionStop,
    /// The stop of a resting order moved away or taken off.
    OrderStop,
}

impl AskKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Entry => "entry",
            Self::Reprice => "reprice",
            Self::PositionStop => "position_stop",
            Self::OrderStop => "order_stop",
        }
    }
}

/// A stop and how many contracts it closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockStop {
    pub quantity: Decimal,
    pub price: Decimal,
}

/// An open position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockPosition {
    pub side: Side,
    pub quantity: Decimal,
    /// The average entry price.
    pub entry: Decimal,
    /// The stops as they stand now; empty is known to have none.
    pub stops: Fact<Vec<LockStop>>,
}

/// An entry resting, or sent and not answered yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockOrder {
    pub side: Side,
    pub quantity: Decimal,
    pub price: Fact<Decimal>,
    pub stops: Vec<LockStop>,
}

/// The trading day so far, in points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockDay {
    /// `YYYY-MM-DD`.
    pub date: String,
    pub result: Decimal,
    /// Every losing close, as a positive sum.
    pub lost: Decimal,
    /// The best the result has been.
    pub best: Decimal,
    pub losing_streak: u32,
    /// Every close, oldest first; at most [`DAY_CLOSES`].
    pub closes: Fact<Vec<LockClose>>,
}

/// The day's closed money on every asset of the same money.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockAccount {
    /// The currency of the order's symbol, which the sum is in.
    pub currency: String,
    pub closed: Fact<Decimal>,
    /// The currencies left out of the sum.
    pub others: Vec<String>,
}

/// One close of the day, and how the day stood until the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockClose {
    /// The local time it was counted at, as [`LockAsk::clock`] writes one.
    pub time: String,
    /// The latest local time told before the next close.
    pub until: String,
    /// What this close alone added.
    pub result: Decimal,
    /// The day's result after it.
    pub day_result: Decimal,
    /// The result so far of the last position closed, its earlier parts
    /// included.
    pub position_result: Decimal,
}

/// One bar of a timeframe the lock reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockBar {
    pub bar: Bar,
    /// It has not closed yet.
    pub forming: bool,
    /// The feed lost data inside it, so its range may be too small.
    pub gap: bool,
}

/// One order about to go, and what is known before it is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockAsk {
    pub kind: AskKind,
    pub symbol: String,
    /// What the market is one of, as the trading lock names it: a lock's values
    /// go by it, and the script does not read it.
    pub asset: Fact<String>,
    pub side: Side,
    /// The quantity about to be sent; a trim may only lower it.
    pub quantity: Decimal,
    /// The smallest quantity step the market trades.
    pub step: Fact<Decimal>,
    /// The order's own price, or the last one for a market order.
    pub price: Fact<Decimal>,
    /// The stops asked for; empty is none.
    pub stops: Vec<LockStop>,
    pub last: Fact<Decimal>,
    /// The market's own time of `last`, in epoch milliseconds.
    pub time: Fact<i64>,
    /// The local time of day, `HH:MM` in the app's time zone, as its host told
    /// it.
    pub clock: Fact<String>,
    /// `Ok(None)` is known flat.
    pub position: Fact<Option<LockPosition>>,
    /// The other entries, never the one asked about.
    pub orders: Fact<Vec<LockOrder>>,
    /// How many closes, or other actions that may change the position, are on
    /// their way.
    pub closing: Fact<usize>,
    pub day: Fact<LockDay>,
    pub account: Fact<LockAccount>,
    /// For each timeframe the lock declared, its bars, oldest first. One left
    /// out is not known.
    pub bars: BTreeMap<String, Fact<Vec<LockBar>>>,
}

impl LockAsk {
    /// The question as a script that reads `reads` gets it: a fact that is not
    /// known carries its reason.
    #[must_use]
    pub fn to_json(&self, reads: &[BarsRead]) -> Value {
        let bars: Map<_, _> = (reads.iter())
            .map(|read| (read.timeframe.clone(), bars_json(read, &self.bars)))
            .collect();
        json!({
            "kind": self.kind.as_str(),
            "symbol": self.symbol,
            "side": side(self.side),
            "quantity": decimal(self.quantity),
            "step": scalar(&self.step, |step| decimal(*step)),
            "price": scalar(&self.price, |price| decimal(*price)),
            "stops": stops_json(&self.stops),
            "last": scalar(&self.last, |last| decimal(*last)),
            "time": scalar(&self.time, |time| json!(time)),
            "clock": scalar(&self.clock, |clock| json!(clock)),
            "position": fields(
                &self.position,
                &["side", "quantity", "entry", "stops"],
                |position| position_json(position.as_ref()),
            ),
            "orders": fields(
                &self.orders,
                &["side", "quantity", "price", "stops"],
                |orders| orders.iter().map(order_json).collect(),
            ),
            "closing": scalar(&self.closing, |closing| json!(closing)),
            "day": fields(
                &self.day,
                &["date", "result", "lost", "best", "losingStreak", "closes"],
                |day| json!({
                    "date": day.date,
                    "result": decimal(day.result),
                    "lost": decimal(day.lost),
                    "best": decimal(day.best),
                    "losingStreak": day.losing_streak,
                    "closes": closes_json(&day.closes),
                }),
            ),
            "account": fields(
                &self.account,
                &["currency", "closed", "others"],
                |account| json!({
                    "currency": account.currency,
                    "closed": scalar(&account.closed, |sum| decimal(*sum)),
                    "others": account.others,
                }),
            ),
            "bars": bars,
        })
    }
}

/// The bars of one timeframe a lock reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarsRead {
    /// As the chart writes it: `"1m"`.
    pub timeframe: String,
    pub interval_ms: i64,
    pub bars: usize,
}

impl BarsRead {
    /// Why `count` bars are not enough, when they are not.
    #[must_use]
    pub fn short_of(&self, count: usize) -> Option<Missing> {
        (count < self.bars).then(|| {
            Missing::new(format!(
                "only {count} of the {} bars it reads are there yet",
                self.bars
            ))
        })
    }
}

/// What a lock declared when it was loaded.
#[derive(Debug, Clone, PartialEq)]
pub struct LockDeclaration {
    pub title: String,
    /// Each `input.*`, in call order: the edit form.
    pub inputs: Vec<InputSpec>,
    /// One per input, in the same order.
    pub details: Vec<InputDetails>,
    pub reads: Vec<BarsRead>,
    /// It is also asked what stands against any entry.
    pub standing: bool,
    /// Its `summary()`, with each value's place as `{name}`.
    pub summary: Option<String>,
}

impl LockDeclaration {
    /// `values`, one per declared input in order, as the script reads them.
    #[must_use]
    pub fn inputs_json(&self, values: &[InputValue]) -> Value {
        inputs_json(&self.inputs, values)
    }

    /// Its `summary()` with `values` in their places.
    #[must_use]
    pub fn summary_of(&self, values: &[InputValue]) -> Option<String> {
        let named = self.inputs.iter().zip(values);
        Some(named.fold(self.summary.clone()?, |said, (spec, value)| {
            let value = match input_json(value) {
                Value::String(text) => text,
                other => other.to_string(),
            };
            said.replace(&format!("{{{}}}", spec.name()), &value)
        }))
    }
}

/// What a lock says about one order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockAnswer {
    /// Nothing to say.
    Nothing,
    /// The order goes, with this said and perhaps something asked.
    Warn(String, Option<Box<YesNo>>),
    /// Only `quantity` goes: above zero, at most what was asked.
    Trim { quantity: Decimal, reason: String },
    /// The order does not go, for this reason, and perhaps something is asked.
    Refuse(String, Option<Box<YesNo>>),
}

impl LockAnswer {
    /// The same without its question.
    fn unasked(self) -> Self {
        match self {
            Self::Warn(why, _) => Self::Warn(why, None),
            Self::Refuse(why, _) => Self::Refuse(why, None),
            other => other,
        }
    }
}

/// What a lock said stands against any entry.
#[derive(Debug, Clone)]
pub struct Stood {
    /// Never a trim: there is no order to trim.
    pub answer: Result<LockAnswer, JsError>,
    /// `[now, of]` answered beside it.
    pub meter: Option<[f64; 2]>,
    /// The inputs it was asked with.
    inputs: Value,
    ask: Value,
    /// The fields of `ask` it read; `None` when it stopped, as they are not known
    /// then.
    read: Option<Vec<String>>,
}

impl Stood {
    /// Whether a lock that read only what this one did reads the same in `ask`.
    /// A fault that is not the script's own, such as no time, says nothing of it.
    fn stays(&self, ask: &Value) -> bool {
        let own = |fault: &JsError| [super::JS_THROWN, JS_LOCK_ANSWER].contains(&fault.code);
        if self.answer.as_ref().is_err_and(|fault| !own(fault)) {
            return false;
        }
        let read = self.read.as_ref();
        read.map_or(self.ask == *ask, |read| {
            read.iter().all(|name| self.ask.get(name) == ask.get(name))
        })
    }
}

/// One loaded lock.
pub struct LockScript {
    runtime: &'static dyn ScriptRuntime,
    /// The wrapped body and the prelude: what every load runs.
    source: String,
    lines: usize,
    /// An engine that ran nothing yet, for the next question.
    ready: Option<Box<dyn Script>>,
    declaration: LockDeclaration,
    inputs: Value,
    /// `ask.answers`.
    replies: Value,
}

impl LockScript {
    /// Load `source` on `runtime` and read its declaration, with every input
    /// at its default.
    ///
    /// # Errors
    ///
    /// The engine's fault while loading or on the declaring run, or a script
    /// that does not declare a `lock()` whose bars can be read.
    pub fn load(runtime: &'static dyn ScriptRuntime, source: &str) -> Result<Self, JsError> {
        let (wrapped, lines) = wrap(source);
        let (_, declared) =
            start(runtime, &wrapped).map_err(|fault| short(error(&fault, lines)))?;
        // The declaring run left its marks on that engine: it asks nothing.
        let mut script = Self::declared(runtime, source, declaration(&declared).map_err(short)?);
        script.prepare()?;
        Ok(script)
    }

    /// `source`, known to declare `declaration`, with every input at its
    /// default. Nothing runs until it is prepared.
    #[must_use]
    pub fn declared(
        runtime: &'static dyn ScriptRuntime,
        source: &str,
        declaration: LockDeclaration,
    ) -> Self {
        let (source, lines) = wrap(source);
        let defaults: Vec<_> = (declaration.inputs.iter())
            .map(InputSpec::default_value)
            .collect();
        Self {
            runtime,
            source,
            lines,
            ready: None,
            inputs: declaration.inputs_json(&defaults),
            replies: json!([]),
            declaration,
        }
    }

    #[must_use]
    pub fn declaration(&self) -> &LockDeclaration {
        &self.declaration
    }

    /// The lock reads `values`, one per declared input in order, as
    /// [`crate::bind_by_position`] binds them.
    pub fn set_inputs(&mut self, values: &[InputValue]) {
        self.inputs = self.declaration.inputs_json(values);
    }

    /// The answers the trader gave its questions, oldest first, as the next
    /// question carries them.
    pub fn tell_replies(&mut self, replies: &[LockReply]) {
        self.replies = replies_json(replies);
    }

    /// Load the engine the next question runs on, if none waits. Call it once
    /// an answer is in, off the order's path; [`Self::ask`] does it itself
    /// when nobody did.
    ///
    /// # Errors
    ///
    /// Why the engine did not load the script again.
    pub fn prepare(&mut self) -> Result<(), JsError> {
        if self.ready.is_none() {
            let loaded = (self.runtime.load(&self.source, LIMITS))
                .map_err(|fault| error(&fault, self.lines))?;
            self.ready = Some(loaded);
        }
        Ok(())
    }

    /// [`Self::prepare`] without waiting for the load: the next question does,
    /// within its own time.
    ///
    /// # Errors
    ///
    /// Why no load was begun.
    pub fn prepare_ahead(&mut self) -> Result<(), JsError> {
        if self.ready.is_none() {
            let loading = (self.runtime.load_ahead(&self.source, LIMITS))
                .map_err(|fault| error(&fault, self.lines))?;
            self.ready = Some(loading);
        }
        Ok(())
    }

    /// Ask about one order.
    ///
    /// # Errors
    ///
    /// Why there is no answer: the script threw, used a fact that is not
    /// known, ran out of its budget, or answered something else.
    pub fn ask(&mut self, ask: &LockAsk) -> Result<LockAnswer, JsError> {
        self.prepare()?;
        let input = self.input(ask);
        let answered = (self.engine()).and_then(|mut engine| engine.call(ASK, &input, BAR_FUEL));
        self.read(answered, ask)
    }

    /// Ask what stands against any entry now. What `ask` says of an order is not
    /// told. `last`, this lock's answer, is given back and nothing runs while
    /// neither an input nor a fact it read changed.
    pub fn stands(&mut self, ask: &LockAsk, last: Option<Stood>) -> Stood {
        let mut told = self.told(ask);
        if let Some(fields) = told.as_object_mut() {
            for order in ["side", "quantity", "price", "stops"] {
                fields.remove(order);
            }
            fields.insert("kind".to_owned(), json!("standing"));
        }
        if let Some(last) = last.filter(|last| last.inputs == self.inputs && last.stays(&told)) {
            return last;
        }
        let input = json!({ "inputs": self.inputs, "ask": told, "standing": true });
        let answered = self.prepare().map(|()| {
            let answered = self.engine();
            answered.and_then(|mut engine| engine.call(ASK, &input, BAR_FUEL))
        });
        let mut meter = None;
        let (answer, read) = match answered {
            Ok(Ok(mut answered)) => {
                let names = answered.get("read").and_then(Value::as_array);
                let names = names.into_iter().flatten().filter_map(Value::as_str);
                let read = names.map(str::to_owned).collect();
                meter = (answered.get_mut("meter"))
                    .and_then(|meter| serde_json::from_value(meter.take()).ok());
                let said = (answered.get_mut("said")).map_or(Value::Null, Value::take);
                let trims = said.get(0).and_then(Value::as_str) == Some("trim");
                let answer = if trims {
                    Err(faulted(
                        "there is no order to trim yet; answer { warn } or { refuse }",
                    ))
                } else {
                    // Nobody pressed anything, so nobody is asked anything.
                    self.read(Ok(said), ask).map(LockAnswer::unasked)
                };
                (answer, Some(read))
            }
            Ok(Err(fault)) => (self.read(Err(fault), ask), None),
            Err(fault) => (Err(fault), None),
        };
        Stood {
            answer,
            meter,
            inputs: self.inputs.clone(),
            ask: told,
            read,
        }
    }

    /// The engine loaded ahead; it answers one question.
    fn engine(&mut self) -> Result<Box<dyn Script>, ScriptFault> {
        self.ready.take().ok_or_else(|| ScriptFault::Host {
            message: "the lock was not loaded ahead of the question".to_owned(),
        })
    }

    fn input(&self, ask: &LockAsk) -> Value {
        json!({ "inputs": self.inputs, "ask": self.told(ask) })
    }

    /// `ask` as this script gets it.
    fn told(&self, ask: &LockAsk) -> Value {
        let mut told = ask.to_json(&self.declaration.reads);
        told["answers"] = self.replies.clone();
        told
    }

    fn read(
        &self,
        answered: Result<Value, ScriptFault>,
        ask: &LockAsk,
    ) -> Result<LockAnswer, JsError> {
        let answered = answered.map_err(|fault| short(error(&fault, self.lines)))?;
        answer(&answered, ask).map_err(|mut fault| {
            // A misspelt word of the answer comes third, after "fault" and why.
            let word = answered.get(2).and_then(Value::as_str);
            if answered.get(0).and_then(Value::as_str) == Some("fault") {
                fault.line = word.and_then(|word| self.line_writing(word));
            }
            short(fault)
        })
    }

    /// The script's first line that writes the field `word: ...`, outside a
    /// line of comment.
    fn line_writing(&self, word: &str) -> Option<usize> {
        let writes = |line: &str| {
            !line.trim_start().starts_with("//")
                && line.match_indices(word).any(|(at, _)| {
                    let after = line[at + word.len()..].trim_start_matches(['"', '\'']);
                    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
                    !line[..at].ends_with(part) && after.trim_start().starts_with(':')
                })
        };
        // The wrapper opens with a line of its own.
        let mut body = self.source.lines().skip(1).take(self.lines);
        body.position(writes).map(|at| at + 1)
    }
}

/// Ask each lock its question, all at the same time, and wait at most `limit`
/// for all of them together. Each answer comes in the order asked, with the
/// time from the start until it was taken. No lock is loaded here: one that
/// was not prepared ([`LockScript::prepare`] or [`LockScript::prepare_ahead`]) is a
/// fault.
pub fn ask_together(
    asked: Vec<(&mut LockScript, &LockAsk)>,
    limit: Duration,
    clock: fn() -> Instant,
) -> Vec<(Result<LockAnswer, JsError>, Duration)> {
    let started = clock();
    let begun: Vec<_> = (asked.into_iter())
        .map(|(lock, ask)| {
            let engine = lock.engine();
            let wait = engine.map(|engine| engine.begin(ASK, lock.input(ask), BAR_FUEL));
            (&*lock, ask, wait)
        })
        .collect();
    (begun.into_iter())
        .map(|(lock, ask, wait)| {
            let answer = lock.read(wait.and_then(|wait| wait(started + limit)), ask);
            (answer, clock().saturating_duration_since(started))
        })
        .collect()
}

/// Why a script over bars is not what `source` is.
pub(super) fn not_here() -> JsError {
    JsError {
        code: JS_LOCK,
        line: None,
        message:
            "a lock() answers about one order; this place takes an indicator() or a strategy()"
                .to_owned(),
    }
}

/// What the declaring run read, or the sentence the author reads.
fn declaration(declared: &Value) -> Result<LockDeclaration, JsError> {
    let refused = |code, message: String| JsError {
        code,
        line: None,
        message,
    };
    let unread = || {
        refused(
            "JS_DECLARATION",
            "the host prelude declared in a shape the host does not read".to_owned(),
        )
    };
    let opened = (declared.get("declared").and_then(Value::as_object)).ok_or_else(|| {
        refused(
            "JS_DECLARATION",
            "the script does not open with lock(\"Title\", reads, answer)".to_owned(),
        )
    })?;
    match opened.get("kind").and_then(Value::as_str) {
        Some("lock") => {}
        Some(kind) => {
            let message = format!("this place takes a lock(); the script opens with {kind}()");
            return Err(refused("JS_DECLARATION", message));
        }
        None => return Err(unread()),
    }
    let list = |of: Option<&Value>| of.and_then(Value::as_array).cloned().ok_or_else(unread);
    let mut reads = Vec::new();
    for entry in list(opened.get("bars"))? {
        let (Some(timeframe), Some(bars)) = (entry[0].as_str(), entry.get(1)) else {
            return Err(unread());
        };
        // One spelling each, the chart's, so no timeframe is read twice.
        let interval = parse_time_interval(timeframe)
            .filter(|&interval_ms| fmt_time_interval(interval_ms) == timeframe);
        let Some(interval_ms) = interval else {
            let message = format!("\"{timeframe}\" is not a timeframe; write one such as \"1m\"");
            return Err(refused(JS_LOCK_READS, message));
        };
        let count = (bars.as_u64().and_then(|bars| usize::try_from(bars).ok()))
            .filter(|bars| (1..=WINDOW_BARS).contains(bars));
        let Some(bars) = count else {
            let message =
                format!("\"{timeframe}\" takes a whole number of 1 to {WINDOW_BARS} bars");
            return Err(refused(JS_LOCK_READS, message));
        };
        reads.push(BarsRead {
            timeframe: timeframe.to_owned(),
            interval_ms,
            bars,
        });
    }
    if reads.iter().map(|read| read.bars).sum::<usize>() > WINDOW_BARS {
        let message = format!("a lock reads at most {WINDOW_BARS} bars, all timeframes together");
        return Err(refused(JS_LOCK_READS, message));
    }
    let inputs = list(declared.get("inputs"))?;
    Ok(LockDeclaration {
        title: (opened.get("title").and_then(Value::as_str))
            .ok_or_else(unread)?
            .to_owned(),
        inputs: (inputs.iter().map(input_spec).collect::<Option<_>>()).ok_or_else(unread)?,
        details: (inputs.iter().map(input_details).collect::<Option<_>>()).ok_or_else(unread)?,
        reads,
        standing: opened.get("standing").and_then(Value::as_bool) == Some(true),
        summary: (opened.get("summary").and_then(Value::as_str)).map(str::to_owned),
    })
}

/// The first `most` characters of `text`, with an ellipsis where it was cut.
fn cut(text: &str, most: usize) -> String {
    let mut chars = text.chars();
    let mut kept: String = chars.by_ref().take(most).collect();
    if chars.next().is_some() {
        kept.push('…');
    }
    kept
}

/// `error` with no more of the script's own text than a person reads.
fn short(mut error: JsError) -> JsError {
    error.message = cut(&error.message, FAULT_CHARS);
    error
}

pub(super) fn faulted(message: impl Into<String>) -> JsError {
    JsError {
        code: JS_LOCK_ANSWER,
        line: None,
        message: message.into(),
    }
}

/// The answer the prelude passed on, its words and its quantity checked.
fn answer(answered: &Value, ask: &LockAsk) -> Result<LockAnswer, JsError> {
    // A question comes third, the one part that is not text.
    let asks = answered.get(2).filter(|part| part.is_object());
    let asks = asks.map(question).transpose()?;
    let texts: Option<Vec<&str>> = answered.as_array().and_then(|parts| {
        let texts = parts.iter().filter(|part| !part.is_object());
        texts.map(Value::as_str).collect()
    });
    let sentence = |key: &str, text: &str| {
        let text = text.trim();
        if !text.chars().any(char::is_alphanumeric) {
            return Err(faulted(format!("the lock's `{key}` has no words; say why")));
        }
        Ok(cut(text, REASON_CHARS))
    };
    match texts.as_deref() {
        Some(["nothing"]) => Ok(LockAnswer::Nothing),
        Some(["warn", text]) => Ok(LockAnswer::Warn(sentence("warn", text)?, asks)),
        Some(["refuse", text]) => Ok(LockAnswer::Refuse(sentence("refuse", text)?, asks)),
        Some(["trim", quantity, reason]) => Ok(LockAnswer::Trim {
            quantity: trimmed(quantity, ask)?,
            reason: sentence("reason", reason)?,
        }),
        Some(["fault", why] | ["fault", why, _]) => Err(faulted(*why)),
        _ => Err(faulted(
            "the host prelude answered in a shape the host does not read",
        )),
    }
}

/// `text` as the quantity to send, when the order may be cut to it.
fn trimmed(text: &str, ask: &LockAsk) -> Result<Decimal, JsError> {
    let plain = |text: &str| text.chars().all(|c| matches!(c, '0'..='9' | '.' | '-'));
    let quantity = match text.split_once('e') {
        // A number below a millionth reaches here as `1e-7`, with at most 17
        // digits; longer text would be rounded, perhaps down to what was asked.
        Some((digits, _)) if plain(digits) && digits.len() <= 20 => {
            Decimal::from_scientific(text).ok()
        }
        None if plain(text) => Decimal::from_str_exact(text).ok(),
        _ => None,
    };
    let Some(quantity) = quantity else {
        return Err(faulted(format!(
            "the lock trims to {text}, which is not a quantity"
        )));
    };
    if matches!(ask.kind, AskKind::PositionStop | AskKind::OrderStop) {
        return Err(faulted(
            "a stop has no quantity to trim; answer { warn } or { refuse }",
        ));
    }
    if quantity <= Decimal::ZERO {
        return Err(faulted(format!(
            "the lock trims to {quantity}; answer {{ refuse }} to send nothing"
        )));
    }
    let asked = ask.quantity.normalize();
    if quantity > asked {
        return Err(faulted(format!(
            "the lock trims to {quantity}, more than the {asked} asked"
        )));
    }
    if let Ok(step) = &ask.step
        && !(quantity.checked_rem(*step)).is_some_and(|rest| rest.is_zero())
    {
        let step = step.normalize();
        return Err(faulted(format!(
            "the lock trims to {quantity}, and this market trades in steps of {step}"
        )));
    }
    Ok(quantity)
}

/// [`fields`] of a number or a text.
fn scalar<T>(fact: &Fact<T>, json: impl FnOnce(&T) -> Value) -> Value {
    fields(fact, &[], json)
}

/// `fact` as the script reads it. The prelude makes one that is not known stop
/// the script, also at each of the `fields` it, or an item of it, would have.
fn fields<T>(fact: &Fact<T>, fields: &[&str], json: impl FnOnce(&T) -> Value) -> Value {
    match fact {
        Ok(known) => json(known),
        Err(why) => json!({ "unknown": why.0, "fields": fields }),
    }
}

/// The newest `read.bars` bars, newest first as every series is, or why there
/// are not that many.
fn bars_json(read: &BarsRead, bars: &BTreeMap<String, Fact<Vec<LockBar>>>) -> Value {
    let missing;
    let known = match bars.get(&read.timeframe) {
        Some(known) => match known.as_ref().map(|known| read.short_of(known.len())) {
            Ok(Some(why)) => {
                missing = Err(why);
                &missing
            }
            _ => known,
        },
        None => {
            missing = Err(Missing::new("this account has no bars of that timeframe"));
            &missing
        }
    };
    fields(known, &BAR_FIELDS, |known| {
        (known.iter().rev().take(read.bars)).map(bar_json).collect()
    })
}

/// What [`bar_json`] writes.
const BAR_FIELDS: [&str; 10] = [
    "time",
    "open",
    "high",
    "low",
    "close",
    "volume",
    "buyVolume",
    "sellVolume",
    "forming",
    "gap",
];

fn bar_json(LockBar { bar, forming, gap }: &LockBar) -> Value {
    json!({
        "time": bar.open_time,
        "open": decimal(bar.open),
        "high": decimal(bar.high),
        "low": decimal(bar.low),
        "close": decimal(bar.close),
        "volume": decimal(bar.volume()),
        "buyVolume": decimal(bar.buy_volume),
        "sellVolume": decimal(bar.sell_volume),
        "forming": forming,
        "gap": gap,
    })
}

fn closes_json(closes: &Fact<Vec<LockClose>>) -> Value {
    let close = |close: &LockClose| {
        json!({
            "time": close.time,
            "until": close.until,
            "result": decimal(close.result),
            "dayResult": decimal(close.day_result),
            "positionResult": decimal(close.position_result),
        })
    };
    fields(
        closes,
        &["time", "until", "result", "dayResult", "positionResult"],
        |closes| closes.iter().map(close).collect(),
    )
}

/// The position as a strategy reads its own, with its stops.
fn position_json(position: Option<&LockPosition>) -> Value {
    let Some(position) = position else {
        return json!({ "side": "flat", "quantity": "0", "entry": null, "stops": [] });
    };
    json!({
        "side": side(position.side),
        "quantity": decimal(position.quantity),
        "entry": decimal(position.entry),
        "stops": fields(&position.stops, &["quantity", "price"], |stops| stops_json(stops)),
    })
}

fn order_json(order: &LockOrder) -> Value {
    json!({
        "side": side(order.side),
        "quantity": decimal(order.quantity),
        "price": scalar(&order.price, |price| decimal(*price)),
        "stops": stops_json(&order.stops),
    })
}

fn stops_json(stops: &[LockStop]) -> Value {
    stops.iter().map(stop_json).collect()
}

fn stop_json(stop: &LockStop) -> Value {
    json!({ "quantity": decimal(stop.quantity), "price": decimal(stop.price) })
}

fn side(side: Side) -> &'static str {
    match side {
        Side::Buy => "buy",
        Side::Sell => "sell",
    }
}

fn decimal(value: Decimal) -> Value {
    Value::String(value.normalize().to_string())
}
