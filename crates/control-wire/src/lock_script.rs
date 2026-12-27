//! `trade.lock.script.*`: the lock scripts watched beside the trading lock,
//! and what each would have answered about every order.
//!
//! Watching only reads: an answer comes after its order went and changes
//! nothing, on any route. The answers never name an account or a server.

use std::collections::{BTreeMap, BTreeSet};

use quantick_control::registry::IdempotencyPolicy;
use quantick_control::wire::WireU64;
use quantick_control_host::authority::{READ, TRADE_MODULE_ID};
use quantick_indicators::javascript::{self as js, AskKind, JsError, LockAnswer, LockAsk};
use quantick_trading::ActionSide;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::native_indicator::Value;
use crate::readback::{EVERY_FORBIDDEN_TEST, Expect, Readback, journal};
use crate::script::{SCRIPT, SCRIPT_PERMISSIONS, STRATEGY_NAME_MAX_BYTES};

/// Journaled by every watch, with its answer.
pub const WATCHED_EVENT_KIND: &str = "trade.lock.script.watched";
/// Journaled by every stop that took one off, with its answer.
pub const STOPPED_EVENT_KIND: &str = "trade.lock.script.stopped";
/// Journaled by every change of inputs, with its answer.
pub const INPUTS_EVENT_KIND: &str = "trade.lock.script.inputs_changed";

/// The answers one read carries when it does not say.
pub const ANSWERS_READ: u32 = 50;

crate::define_capability! {
    call;
    pub const WATCH_CAPABILITY_ID: &str = "trade.lock.script.watch";
    input: struct WatchInput {
        /// A `.js` file name in the strategy library, as
        /// `strategy.script.list` reports it.
        #[schemars(length(min = 1, max = STRATEGY_NAME_MAX_BYTES))]
        pub script: String,
    },
    spec: WATCH = {
        module: TRADE_MODULE_ID,
        title: "Watch a lock script",
        description: "Reads a .js file from the strategy library that opens with lock() and watches it: from the next frame on, after each entry, repriced entry or loosened stop the trading lock let go, one the broker then refused included, the script is asked about it and what it would have answered is kept for trade.lock.script.answers. One the trading lock refused, an order that only reduces, a cancel or a tighter stop is not asked about. script.save with role lock puts one there, and strategy.script.list names the files. It only reads: no order is changed, delayed or refused, on any route, and nothing pops up or rings. The text watched is the file's now, not one edited later; watch it again to take an edit, which puts every input back at its default; the same text keeps them. Kept across restarts. A script that is no lock is refused with its fault. At most 16 are watched. Journaled as trade.lock.script.watched.",
        permissions: SCRIPT_PERMISSIONS,
        stale_input_safety: Some("The call names the lock it wants watched; repeating it watches the file as it is then, under the same name."),
        posture: SCRIPT,
    },
}

crate::define_capability! {
    call;
    pub const STOP_CAPABILITY_ID: &str = "trade.lock.script.stop";
    input: struct StopInput {
        /// The name it is watched under.
        #[schemars(length(min = 1, max = STRATEGY_NAME_MAX_BYTES))]
        pub script: String,
    },
    result: struct StopResult {
        pub script: String,
        /// False when no lock was watched under that name.
        pub stopped: bool,
    },
    spec: STOP = {
        module: TRADE_MODULE_ID,
        title: "Stop watching a lock script",
        description: "Takes one lock script off the watched list, also after a restart; the answers it gave stay readable. A name nothing is watched under answers stopped: false. A stop that took one off is journaled as trade.lock.script.stopped.",
        permissions: SCRIPT_PERMISSIONS,
        stale_input_safety: Some("The call names the lock it wants off the list; repeating it answers stopped: false."),
        posture: SCRIPT,
    },
}

crate::define_capability! {
    call;
    pub const INPUTS_CAPABILITY_ID: &str = "trade.lock.script.inputs.set";
    input: struct InputsInput {
        /// The name it is watched under.
        #[schemars(length(min = 1, max = STRATEGY_NAME_MAX_BYTES))]
        pub script: String,
        /// New values by input name; one left out keeps its value.
        pub values: BTreeMap<String, Value>,
    },
    spec: INPUTS = {
        module: TRADE_MODULE_ID,
        title: "Set a watched lock script's inputs",
        description: "Sets inputs of one watched lock script by the names trade.lock.script.watch and .answers list with what each takes, a value written with its type, such as {\"Most points\": {\"type\": \"float\", \"value\": \"40\"}}; kept across restarts. Used from the next order asked about; an order that already went is not asked again. An unknown name, or a value of another type or outside the input's limits, is refused and nothing changes. Journaled as trade.lock.script.inputs_changed.",
        permissions: SCRIPT_PERMISSIONS,
        stale_input_safety: Some("The call names the values it wants; repeating it leaves the same ones."),
        posture: SCRIPT,
    },
}

crate::define_capability! {
    call;
    pub const ANSWERS_CAPABILITY_ID: &str = "trade.lock.script.answers";
    input: struct AnswersInput {
        /// Only answers with a greater sequence, the oldest of them first;
        /// absent for the newest.
        #[serde(default)]
        pub after: Option<WireU64>,
        /// The most answers to return, 50 when absent.
        #[serde(default)]
        #[schemars(range(min = 1, max = 256))]
        pub limit: Option<u32>,
    },
    result: struct AnswersResult {
        /// The locks watched now.
        pub locks: Vec<WatchedLock>,
        /// Why the saved list was not used, when it was not. While a newer
        /// quantick's file stands there, every change is refused.
        pub list_problem: Option<String>,
        /// In the order they were taken.
        pub answers: Vec<Answer>,
        /// The newest sequence of the session (0: none yet).
        pub last_sequence: WireU64,
        /// The oldest sequence still kept (0: none kept). An `after` below
        /// this minus one means the answers between were dropped unread.
        pub oldest_sequence: WireU64,
        /// Orders no lock was asked about, because they came too fast.
        pub orders_lost: WireU64,
    },
    spec: ANSWERS = {
        module: TRADE_MODULE_ID,
        title: "Read the watched lock scripts and their answers",
        description: "Reads every watched lock script (its title, its inputs, whether its file still is the text watched, and why one is not asked) and what each would have answered about the orders since the app started: the question as it stood before the order went, with each fact either known or missing with its reason, then nothing, warn, trim, refuse or a fault, and the time the script took. None of it touched an order, and an answer does not say whether the broker then refused the order. The newest 256 answers are kept, not saved; each is also one LOCK_WATCH_ANSWER line in the run log. Pass after = the last sequence read for only newer ones. Needs observe.paper, since a question holds the position and the day. Changes nothing.",
        permissions: &["observe", "observe.paper", "observe.user_text"],
        stale_input_safety: None,
        posture: READ,
    },
}

/// One watched lock script.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WatchedLock {
    /// The file name it is watched under.
    pub script: String,
    /// The title it declares; absent when it no longer loads.
    pub title: Option<String>,
    /// Absent when it no longer loads, as what it declares is not known then;
    /// the values stay kept.
    pub inputs: Option<Vec<LockInput>>,
    /// Whether its file still is the text being watched.
    pub file: LockFile,
    /// Why it is asked about no order; absent while it is.
    pub not_asked: Option<String>,
}

/// One input a lock declares.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LockInput {
    /// What `trade.lock.script.inputs.set` calls it.
    pub name: String,
    pub title: String,
    pub value: Value,
    /// The values it takes, with its default as `values` writes one.
    #[serde(default)]
    pub takes: String,
}

/// What became of the file a lock was watched from.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LockFile {
    /// It holds the text being watched.
    Same,
    /// It holds another text; the watched one is still asked.
    Edited,
    /// The library no longer has it; the watched text is still asked.
    Missing,
    /// It cannot be read; the watched text is still asked.
    Unreadable,
}

/// What one lock would have answered about one order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    /// Increasing from 1 for the session; never reused.
    pub sequence: WireU64,
    /// When the answer was taken, UTC milliseconds.
    pub utc_ms: i64,
    /// The lock's name.
    pub script: String,
    /// `sim`, `demo` or `real`.
    pub route: String,
    /// The order was placed on a recording being played.
    pub replay: bool,
    pub question: Question,
    /// The names of the question's facts that were not known.
    pub missing: BTreeSet<String>,
    pub answer: Verdict,
    /// Microseconds until its answer was taken; the locks are asked about one
    /// order at the same time. Absent when it was not asked.
    pub took_us: Option<WireU64>,
}

/// A fact, or why it was not known.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fact<T = String> {
    Known(T),
    /// The reason.
    Missing(String),
}

impl<T> Fact<T> {
    fn of<U>(fact: &js::Fact<U>, known: impl FnOnce(&U) -> T) -> Self {
        match fact {
            Ok(fact) => Self::Known(known(fact)),
            Err(why) => Self::Missing(why.to_string()),
        }
    }
}

/// One order as the lock was told of it. Prices and quantities are decimal
/// text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Question {
    pub kind: QuestionKind,
    pub symbol: String,
    pub side: ActionSide,
    pub quantity: String,
    /// The smallest quantity step the market trades.
    pub step: Fact<String>,
    /// The order's own price, or the last one for a market order.
    pub price: Fact<String>,
    /// The stops asked for; empty is none.
    pub stops: Vec<Stop>,
    pub last: Fact<String>,
    /// The market's own time of `last`, epoch milliseconds.
    pub time: Fact<i64>,
    /// The local time of day, `HH:MM`.
    pub clock: Fact<String>,
    /// `null` is known flat.
    pub position: Fact<Option<Position>>,
    /// The other entries resting or on their way.
    pub orders: Fact<Vec<RestingOrder>>,
    /// Closes, and other actions that may change the position, on their way.
    pub closing: Fact<u32>,
    pub day: Fact<Day>,
    /// The bars it read, by timeframe.
    pub bars: BTreeMap<String, Fact<Bars>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuestionKind {
    /// A new order.
    Entry,
    /// A resting order given another price.
    Reprice,
    /// The stop of the open position moved away or taken off.
    PositionStop,
    /// The stop of a resting order moved away or taken off.
    OrderStop,
}

/// A stop and how many contracts it closes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stop {
    pub quantity: String,
    pub price: String,
}

/// The open position.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Position {
    pub side: ActionSide,
    pub quantity: String,
    /// The average entry price.
    pub entry: String,
    /// Empty is known to have none.
    pub stops: Fact<Vec<Stop>>,
}

/// An entry resting, or sent and not answered yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RestingOrder {
    pub side: ActionSide,
    pub quantity: String,
    pub price: Fact<String>,
    pub stops: Vec<Stop>,
}

/// The trading day before the order, in points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Day {
    /// `YYYY-MM-DD`.
    pub date: String,
    pub result: String,
    /// Every losing close, as a positive sum.
    pub lost: String,
    /// The best the result has been.
    pub best: String,
    pub losing_streak: u32,
    /// How many closes it read.
    pub closes: Fact<u32>,
}

/// The bars of one timeframe, in short.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bars {
    /// How many there were, the forming one included.
    pub count: u32,
    /// How many of them the feed lost data in.
    pub gaps: u32,
    /// Open time of the oldest, epoch milliseconds.
    pub first_ms: Option<i64>,
    /// The newest, still forming.
    pub newest: Option<Candle>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Candle {
    pub open_time_ms: i64,
    pub open: String,
    pub high: String,
    pub low: String,
    pub close: String,
}

/// What a lock said.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "says", rename_all = "snake_case")]
pub enum Verdict {
    Nothing,
    /// The order would have gone, with this said.
    Warn {
        reason: String,
    },
    /// Only `quantity` would have gone.
    Trim {
        quantity: String,
        reason: String,
    },
    /// The order would not have gone.
    Refuse {
        reason: String,
    },
    /// The script did not answer: a stable code and what went wrong.
    /// `LOCK_NOT_ASKED` is an order it was not asked about.
    Fault {
        code: String,
        /// The script's line, when it is known.
        line: Option<u32>,
        message: String,
    },
}

fn text(number: Decimal) -> String {
    number.normalize().to_string()
}

fn count(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

fn stops(stops: &[js::LockStop]) -> Vec<Stop> {
    let stop = |stop: &js::LockStop| Stop {
        quantity: text(stop.quantity),
        price: text(stop.price),
    };
    stops.iter().map(stop).collect()
}

impl From<&LockAsk> for Question {
    fn from(ask: &LockAsk) -> Self {
        let price = |price: &Decimal| text(*price);
        Self {
            kind: match ask.kind {
                AskKind::Entry => QuestionKind::Entry,
                AskKind::Reprice => QuestionKind::Reprice,
                AskKind::PositionStop => QuestionKind::PositionStop,
                AskKind::OrderStop => QuestionKind::OrderStop,
            },
            symbol: ask.symbol.clone(),
            side: ActionSide::from(ask.side),
            quantity: text(ask.quantity),
            step: Fact::of(&ask.step, price),
            price: Fact::of(&ask.price, price),
            stops: stops(&ask.stops),
            last: Fact::of(&ask.last, price),
            time: Fact::of(&ask.time, |time| *time),
            clock: Fact::of(&ask.clock, String::clone),
            position: Fact::of(&ask.position, |position| {
                position.as_ref().map(|position| Position {
                    side: ActionSide::from(position.side),
                    quantity: text(position.quantity),
                    entry: text(position.entry),
                    stops: Fact::of(&position.stops, |held| stops(held)),
                })
            }),
            orders: Fact::of(&ask.orders, |orders| {
                (orders.iter())
                    .map(|order| RestingOrder {
                        side: ActionSide::from(order.side),
                        quantity: text(order.quantity),
                        price: Fact::of(&order.price, price),
                        stops: stops(&order.stops),
                    })
                    .collect()
            }),
            closing: Fact::of(&ask.closing, |closing| count(*closing)),
            day: Fact::of(&ask.day, |day| Day {
                date: day.date.clone(),
                result: text(day.result),
                lost: text(day.lost),
                best: text(day.best),
                losing_streak: day.losing_streak,
                closes: Fact::of(&day.closes, |closes| count(closes.len())),
            }),
            bars: (ask.bars.iter())
                .map(|(timeframe, bars)| (timeframe.clone(), Fact::of(bars, |bars| in_short(bars))))
                .collect(),
        }
    }
}

fn in_short(bars: &[js::LockBar]) -> Bars {
    Bars {
        count: count(bars.len()),
        gaps: count(bars.iter().filter(|bar| bar.gap).count()),
        first_ms: bars.first().map(|bar| bar.bar.open_time),
        newest: bars.last().map(|js::LockBar { bar, .. }| Candle {
            open_time_ms: bar.open_time,
            open: text(bar.open),
            high: text(bar.high),
            low: text(bar.low),
            close: text(bar.close),
        }),
    }
}

impl From<&Result<LockAnswer, JsError>> for Verdict {
    fn from(answer: &Result<LockAnswer, JsError>) -> Self {
        match answer {
            Ok(LockAnswer::Nothing) => Self::Nothing,
            Ok(LockAnswer::Warn(reason)) => Self::Warn {
                reason: reason.clone(),
            },
            Ok(LockAnswer::Trim { quantity, reason }) => Self::Trim {
                quantity: text(*quantity),
                reason: reason.clone(),
            },
            Ok(LockAnswer::Refuse(reason)) => Self::Refuse {
                reason: reason.clone(),
            },
            Err(fault) => Self::Fault {
                code: fault.code.to_owned(),
                line: fault.line.map(count),
                message: fault.message.clone(),
            },
        }
    }
}

/// How a client reconciles an interrupted change.
pub const READBACKS: &[Readback] = &[
    journal(
        WATCH_CAPABILITY_ID,
        IdempotencyPolicy::Forbidden,
        WATCHED_EVENT_KIND,
        "payload.script",
        "an event after the pre-call cursor names the script the call asked for",
        &[EVERY_FORBIDDEN_TEST],
    )
    .replays(1, Expect::Stays, r#"{"script": "keyed.js"}"#),
    journal(
        STOP_CAPABILITY_ID,
        IdempotencyPolicy::Forbidden,
        STOPPED_EVENT_KIND,
        "payload.script",
        "an event after the pre-call cursor names the script the call asked for",
        &[EVERY_FORBIDDEN_TEST],
    )
    .replays(1, Expect::Stays, r#"{"script": "keyed.js"}"#),
    journal(
        INPUTS_CAPABILITY_ID,
        IdempotencyPolicy::Forbidden,
        INPUTS_EVENT_KIND,
        "payload.inputs",
        "an event after the pre-call cursor names the script with the values asked for",
        &[EVERY_FORBIDDEN_TEST],
    )
    .replays(1, Expect::Stays, r#"{"script": "keyed.js", "values": {}}"#),
];
