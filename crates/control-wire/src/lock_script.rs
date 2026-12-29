//! `trade.lock.script.*`: the lock scripts watched beside the trading lock,
//! and what each answered about every order.
//!
//! Watching only reads: an answer comes after its order went and changes
//! nothing, on any route. One that counts is asked before an order on the
//! simulator goes, and heard; a broker's order it only watches. The answers
//! never name an account or a server.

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
/// Journaled by every change of whether one counts, with its answer.
pub const COUNTED_EVENT_KIND: &str = "trade.lock.script.count_changed";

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
    result: struct WatchResult {
        #[serde(flatten)]
        pub lock: WatchedLock,
        /// The values it had that this text does not take, each with why.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub inputs_dropped: Vec<String>,
    },
    spec: WATCH = {
        module: TRADE_MODULE_ID,
        title: "Watch a lock script",
        description: "Reads a .js file from the strategy library that opens with lock() and watches it: from the next frame on, after each entry, repriced entry, exit left resting once its position is gone, or loosened stop the trading lock let go, one the broker then refused included, the script is asked about it and what it would have answered is kept for trade.lock.script.answers. One the trading lock refused, an order that only reduces, a cancel or a tighter stop is not asked about. script.save with role lock puts one there, and strategy.script.list names the files. It only reads: no order is changed, delayed or refused, on any route, and nothing pops up or rings, until trade.lock.script.count has it count. The text watched is the file's now, not one edited later; watch it again to take an edit. Its inputs keep their values by key, or by title without one; a value never changed follows the text's new default, and inputs_dropped names each value the new text no longer takes, with why. One that counts goes on counting, and takes the new text at once when the trader watches it and today has no trade, lock or open position, else tomorrow, from midnight in the app's time zone (waits_until_next_session); until then a tighter input counts on the old one. Kept across restarts. A script that is no lock is refused with its fault. At most 16 are watched. Journaled as trade.lock.script.watched.",
        permissions: SCRIPT_PERMISSIONS,
        stale_input_safety: Some("The call names the lock it wants watched; repeating it watches the file as it is then, under the same name."),
        posture: SCRIPT,
    },
}

crate::define_capability! {
    call;
    pub const COUNT_CAPABILITY_ID: &str = "trade.lock.script.count";
    input: struct CountInput {
        /// The name it is watched under.
        #[schemars(length(min = 1, max = STRATEGY_NAME_MAX_BYTES))]
        pub script: String,
        /// Whether it counts, or is only watched.
        pub counts: bool,
    },
    result: struct CountResult {
        pub script: String,
        pub counts: bool,
        /// Today it goes on as before; the change starts at the next session
        /// date.
        pub waits_until_next_session: bool,
    },
    spec: COUNT = {
        module: TRADE_MODULE_ID,
        title: "Have a lock script count, or only watch",
        description: "Switches one watched lock script (trade.lock.script.watch) between watching and counting. One that counts is asked before each order the trading lock let go that opens or grows a position on the simulator, live or on a recording, and before a stop there is moved away or taken off; all of them are asked at once and the strictest answer stands: a refusal, the smallest trim, a warning, nothing. One that is late, broken, stuck or does not load refuses new entries, naming itself. The close and flatten calls, a cancel, a tighter stop and the kill switch never ask. An order that only reduces the position is not asked about, whatever other exits rest; one still resting once that position is gone is asked about then, as a reprice, and cancelled if refused. A position's stop is asked about whenever it moves away, within a profit too; a stop of a resting order is not while the farthest ends no farther, its stops risk no more together and no contract loses its stop. A part of an exit ladder beyond the order's size, which no script can be told of, is left out of a new order, and a resting order is given none; one that has one can only have its stops moved closer, get a ladder within its size or be cancelled. On a demo or real account it is only watched. Counting starts at once. Ending it takes effect at once when the trader does it and today has no trade, lock or open position, else tomorrow, from midnight in the app's time zone; waits_until_next_session says which. Kept across restarts. Each order asked about is kept in lock-decisions.jsonl with its question and answers. Journaled as trade.lock.script.count_changed.",
        permissions: SCRIPT_PERMISSIONS,
        stale_input_safety: Some("The call names the lock and what it wants of it; repeating it leaves the same."),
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
        /// It counted, and does so until the next session date.
        pub waits_until_next_session: bool,
    },
    spec: STOP = {
        module: TRADE_MODULE_ID,
        title: "Stop watching a lock script",
        description: "Takes one lock script off the watched list, also after a restart; the answers it gave stay readable. One that counts ends at once when the trader stops it and today has no trade, lock or open position, else it counts until midnight in the app's time zone (waits_until_next_session); no change of the zone brings the end of what an agent changed nearer. A name nothing is watched under answers stopped: false. A stop that took one off is journaled as trade.lock.script.stopped.",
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
        /// New values by input name; one left out keeps its value, and null
        /// puts it back at its default, or with `asset` at the common value.
        pub values: BTreeMap<String, Option<Value>>,
        /// Set them for this asset alone, such as `WIN` for each of its
        /// contracts: only inputs whose `assets` is there.
        #[serde(default)]
        #[schemars(length(min = 1, max = 64))]
        pub asset: Option<String>,
    },
    spec: INPUTS = {
        module: TRADE_MODULE_ID,
        title: "Set a watched lock script's inputs",
        description: "Sets inputs of one watched lock script by the names trade.lock.script.watch and .answers list with what each takes, a value written with its type, such as {\"Most points\": {\"type\": \"float\", \"value\": \"40\"}}; kept across restarts. With asset they hold on every chart of that asset alone, and the others go by the common value; one no chart traded since the start is refused. Used from the next order asked about; an order that already went is not asked again. One that counts takes a tighter value at once, by the input's looser. A looser one, or any change of an input without looser, waits for tomorrow, from midnight in the app's time zone (waits_until_next_session), when an agent sets it or today has a trade, lock or open position. An unknown name, or a value of another type or outside the input's limits, is refused and nothing changes. Journaled as trade.lock.script.inputs_changed.",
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
        /// The locks asked on the live simulator today, without a change that
        /// waits.
        pub counting_today: Vec<String>,
        /// Why the newest decision is not in lock-decisions.jsonl.
        pub decisions_problem: Option<String>,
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
        description: "Reads every watched lock script and what each answered, or would have, about the orders since the app started: the question as it stood, its answer and the time it took. An answer with order is of a lock that counts, asked before the order went; one without touched no order, and does not say whether the broker refused it. The newest 256 are kept, not saved; the run log has each too. Changes nothing.",
        permissions: &["observe", "observe.paper", "observe.user_text"],
        stale_input_safety: None,
        posture: READ,
    },
}

// One watched lock script. Short comments here are no doc comments: they would
// go into the descriptor of the answers, which is near its limit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WatchedLock {
    /// The file name it is watched under.
    pub script: String,
    /// The title it declares; absent when it no longer loads.
    pub title: Option<String>,
    /// Absent when it no longer loads, as what it declares is not known then;
    /// the values stay kept.
    pub inputs: Option<Vec<LockInput>>,
    /// While it counts by inputs that differ from those: what the next simulator
    /// order on the chart in view is asked with, until the next session date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_in_force: Option<Vec<LockInput>>,
    pub file: LockFile,
    /// Why it is not watched; one that counts is still asked.
    pub not_asked: Option<String>,
    /// On the simulator only; false for one only watched.
    pub counts: bool,
    /// A change of it waits for the next session date.
    pub waits_until_next_session: bool,
    /// What it last said of any entry, without an order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing: Option<String>,
}

// One input a lock declares.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LockInput {
    /// What `trade.lock.script.inputs.set` calls it.
    pub name: String,
    pub title: String,
    pub value: Value,
    /// The values it takes, with its default as `values` writes one.
    #[serde(default)]
    pub takes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// `up` or `down`: the way that lets more through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looser: Option<String>,
    /// The assets with a value of their own; absent when none may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<BTreeMap<String, Value>>,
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

// What one lock answered, or would have, about one order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    /// Increasing from 1 for the session; never reused.
    pub sequence: WireU64,
    /// When the answer was taken, UTC milliseconds.
    pub utc_ms: i64,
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
    /// What became of the order; absent for a lock only watched.
    pub order: Option<Became>,
}

/// What became of an order counting locks were asked about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "became", rename_all = "snake_case")]
pub enum Became {
    /// The counting locks refused it.
    Refused,
    /// The trading lock refused it at the size they left.
    RefusedByTradingLock {
        reason: String,
    },
    /// They let it go, and something else kept it from being sent.
    NotSent,
    Sent {
        quantity: String,
    },
    /// It was sent, and the venue rejected it.
    Rejected {
        quantity: String,
        reason: String,
    },
}

// A fact, or why it was not known. No doc comment: the schema repeats it for
// each kind of fact, and the descriptor of the answers is near its limit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fact<T = String> {
    Known(T),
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

/// One order as the lock was told of it: each fact `known`, or `missing` with
/// the reason. Prices and quantities are decimal text.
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

// The open position.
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

// The bars of one timeframe, in short.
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
            Ok(LockAnswer::Warn(reason, _)) => Self::Warn {
                reason: reason.clone(),
            },
            Ok(LockAnswer::Trim { quantity, reason }) => Self::Trim {
                quantity: text(*quantity),
                reason: reason.clone(),
            },
            Ok(LockAnswer::Refuse(reason, _)) => Self::Refuse {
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
        COUNT_CAPABILITY_ID,
        IdempotencyPolicy::Forbidden,
        COUNTED_EVENT_KIND,
        "payload.counts",
        "an event after the pre-call cursor names the script and what was asked of it",
        &[EVERY_FORBIDDEN_TEST],
    )
    .replays(
        1,
        Expect::Stays,
        r#"{"script": "keyed.js", "counts": true}"#,
    ),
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
