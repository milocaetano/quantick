//! A JavaScript script armed as an alarm or a strategy: the shared host,
//! [`quantick_indicators::javascript`], runs its body on each closed bar, and
//! each `alert` it raised becomes an [`Intent`]. An intent becomes the
//! [`Signal`](crate::Signal) the kernel judges on the closed bar, so a
//! JavaScript order goes through the kernel's gates, runner, trading lock
//! and simulator-only rule.
//!
//! The loaded engine script is `!Send`: a run stays on the thread that owns
//! the instance it belongs to.

use quantick_engine::{Bar, Side};
use quantick_indicators::javascript::{JsError, JsScript, WarmingUp, Warmth};
use quantick_indicators::{FootprintBar, IndicatorBar};
use quantick_trading::{Fill, FillRole};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::compiled::ScriptFault;
use crate::script_runtime::ScriptRuntime;

/// A host fault as the trader reads it.
pub(crate) fn fault_of(error: JsError) -> ScriptFault {
    ScriptFault {
        line: error.line,
        code: error.code,
        message: error.message,
    }
}

/// One ring or order an `alert` raised: the side, and the text the badge
/// shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Intent {
    pub(crate) side: Side,
    pub(crate) text: String,
}

/// The instance's own position, as the fills it heard built it.
#[derive(Debug, Clone, Default)]
struct Position {
    side: Option<Side>,
    quantity: Decimal,
    entry: Option<Decimal>,
}

/// One script running for one instance.
pub(crate) struct JsRun {
    /// Boxed: the window and the engine handle are large.
    script: Box<JsScript>,
    position: Position,
    /// The fills heard since the last closed bar, as the body reads them.
    fills: Vec<Value>,
}

impl JsRun {
    /// A fresh run of `source` on `runtime`.
    pub(crate) fn start(
        runtime: &'static dyn ScriptRuntime,
        source: &str,
    ) -> Result<Self, ScriptFault> {
        Ok(Self {
            script: Box::new(JsScript::load(runtime, source).map_err(fault_of)?),
            position: Position::default(),
            fills: Vec::new(),
        })
    }

    /// Run the body on one closed bar, whose footprint POC was `poc`: the
    /// intents its alerts raised.
    pub(crate) fn on_closed_bar(
        &mut self,
        bar: &Bar,
        poc: Option<Decimal>,
    ) -> Result<Vec<Intent>, ScriptFault> {
        let bar = IndicatorBar::from(&FootprintBar {
            bar: bar.clone(),
            poc,
        });
        let account = json!({
            "position": self.position.json(),
            "fills": std::mem::take(&mut self.fills),
        });
        let mut intents = Vec::new();
        (self.script)
            .run(std::slice::from_ref(&bar), &account, |output| {
                intents.extend((output.alerts.into_iter()).map(|alert| Intent {
                    side: alert.side,
                    text: alert.message,
                }));
            })
            .map_err(|(_, error)| fault_of(error))?;
        Ok(intents)
    }

    /// Run the body over `bars`, closed before the arm, in the host's own
    /// batches: the window, `state`, `cvd` and the carried `ta.*` values then
    /// stand where the chart's copy of the script has them. Alerts are
    /// dropped: these closes ring and place nothing.
    pub(crate) fn warm(&mut self, bars: &[(Bar, Option<Decimal>)]) -> Result<(), ScriptFault> {
        let bars: Vec<IndicatorBar> = (bars.iter())
            .map(|(bar, poc)| {
                IndicatorBar::from(&FootprintBar {
                    bar: bar.clone(),
                    poc: *poc,
                })
            })
            .collect();
        let account = json!({ "position": self.position.json() });
        (self.script)
            .run(&bars, &account, |_| {})
            .map_err(|(_, error)| fault_of(error))
    }

    /// Start [`Self::warm`]'s run over `bars` on a copy of `source`, off
    /// the frame `runtime` detaches it from; [`Self::adopt`] takes what it
    /// leaves.
    pub(crate) fn warm_up(
        &self,
        runtime: &'static dyn ScriptRuntime,
        source: &str,
        bars: Vec<(Bar, Option<Decimal>)>,
    ) -> WarmingUp {
        let bars = (bars.into_iter())
            .map(|(bar, poc)| FootprintBar { bar, poc })
            .collect();
        let account = json!({ "position": self.position.json() });
        WarmingUp::start(runtime, source, bars, account)
    }

    /// Stand where a finished warm-up left the copy it ran.
    pub(crate) fn adopt(&mut self, warmth: Warmth) {
        self.script.adopt(warmth);
    }

    /// One of this instance's own fills: the position moves, and the next
    /// closed bar reads it in `fills`.
    pub(crate) fn on_fill(&mut self, fill: &Fill) {
        self.position.hear(fill);
        self.fills.push(fill_json(fill));
    }

    /// The series was rebuilt: the state, the window and any unread fill are
    /// forgotten. The position is the account's and stays.
    pub(crate) fn reset(&mut self) {
        self.script.reset();
        self.fills.clear();
    }
}

impl Position {
    fn hear(&mut self, fill: &Fill) {
        if let FillRole::Entry(_) = fill.role {
            self.side = Some(fill.side);
            self.quantity += fill.quantity;
            self.entry = Some(fill.price);
            return;
        }
        self.quantity = (self.quantity - fill.quantity).max(Decimal::ZERO);
        if self.quantity.is_zero() {
            *self = Self::default();
        }
    }

    fn json(&self) -> Value {
        json!({
            "side": self.side.map_or("flat", side_word),
            "quantity": self.quantity.normalize().to_string(),
            "entry": self.entry.map(|price| price.normalize().to_string()),
        })
    }
}

fn side_word(side: Side) -> &'static str {
    match side {
        Side::Buy => "buy",
        Side::Sell => "sell",
    }
}

fn decimal(value: Decimal) -> Value {
    Value::String(value.normalize().to_string())
}

fn fill_json(fill: &Fill) -> Value {
    let role = match fill.role {
        FillRole::Entry(_) => "entry",
        FillRole::StopLoss => "stop_loss",
        FillRole::TakeProfit => "take_profit",
        FillRole::Close => "close",
        FillRole::Reset => "reset",
    };
    json!({
        "side": side_word(fill.side),
        "price": decimal(fill.price),
        "quantity": decimal(fill.quantity),
        "time": fill.timestamp_ms,
        "role": role,
    })
}
