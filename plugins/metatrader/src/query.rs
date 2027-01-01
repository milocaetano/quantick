//! What is read from the terminal on demand: the symbol list and candles, each
//! one run of `quantick_plugin_query.py`, one at a time.

use std::sync::Arc;
use std::time::{Duration, Instant};

use quantick_feed_mt5::report_for_line;
use quantick_plugin_kit::candles::CandleRequest;
use quantick_plugin_protocol::{Decimal, PluginCandleWire, PluginSymbolInfoWire, PluginToHostMsg};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::{Mutex, Semaphore};
use tracing::warn;

use crate::{Settings, process};

/// A read still unanswered by then is killed.
const TIMEOUT: Duration = Duration::from_secs(60);
/// The list is searched on every keystroke: how long a read one is kept, and
/// how long a failure is answered without reading again.
const LIST_KEPT: Duration = Duration::from_secs(3_600);
const FAILURE_KEPT: Duration = Duration::from_secs(5);

/// The symbol list, or why it could not be read.
type Listed = Result<Arc<Vec<PluginSymbolInfoWire>>, String>;

#[derive(Deserialize)]
struct Symbols {
    symbols: Vec<PluginSymbolInfoWire>,
}

/// `(open ms, open, high, low, close, volume)`.
type Row = (i64, Decimal, Decimal, Decimal, Decimal, Decimal);

#[derive(Deserialize)]
struct Candles {
    interval_ms: i64,
    candles: Vec<Row>,
    partial: bool,
}

#[derive(Clone)]
pub(crate) struct Terminal {
    settings: Arc<Settings>,
    one_at_a_time: Arc<Semaphore>,
    /// The last answer about the list, and until when it holds.
    symbols: Arc<Mutex<Option<(Instant, Listed)>>>,
}

impl Terminal {
    pub(crate) fn new(settings: Settings) -> Self {
        Self {
            settings: Arc::new(settings),
            one_at_a_time: Arc::new(Semaphore::new(1)),
            symbols: Arc::default(),
        }
    }

    /// Held while reading, so the searches that wait share the answer.
    pub(crate) async fn symbols(&self) -> Listed {
        let mut kept = self.symbols.lock().await;
        if let Some((_, listed)) = kept.as_ref().filter(|(until, _)| Instant::now() < *until) {
            return listed.clone();
        }
        let listed = match self.read::<Symbols>(vec!["symbols".to_owned()]).await {
            Ok(answer) if answer.symbols.is_empty() => {
                Err("the terminal listed no symbols".to_owned())
            }
            answer => answer.map(|answer| Arc::new(answer.symbols)),
        };
        let holds = if listed.is_ok() {
            LIST_KEPT
        } else {
            FAILURE_KEPT
        };
        *kept = Some((Instant::now() + holds, listed.clone()));
        listed
    }

    /// The terminal's answer to `request`, else `pushed`, the frames of what
    /// the bridge sent on its own, said incomplete.
    pub(crate) async fn candles(
        &self,
        mut request: CandleRequest,
        mut pushed: Vec<PluginToHostMsg>,
    ) -> Vec<PluginToHostMsg> {
        let mut args = vec!["candles".to_owned()];
        let mut arg = |name: &str, value: String| args.extend([format!("--{name}"), value]);
        arg("symbol", request.symbol.clone());
        arg("interval-ms", request.interval_ms.to_string());
        arg("span-ms", request.span_ms.to_string());
        if let Some(before_ms) = request.before_ms {
            arg("before-ms", before_ms.to_string());
        }
        if let Some(cache) = &self.settings.clock_cache {
            arg("clock-cache", cache.display().to_string());
        }
        match self.read::<Candles>(args).await {
            Ok(answer) => {
                request.interval_ms = answer.interval_ms;
                let candles: Vec<_> = (answer.candles.into_iter())
                    .map(|row| candle(row, answer.interval_ms))
                    .collect();
                request.frames(&candles, true, !answer.partial)
            }
            Err(why) => {
                warn!(symbol = %request.symbol, %why, "candles come from what the bridge sent");
                if let Some(PluginToHostMsg::OhlcvHistory { incomplete, .. }) = pushed.last_mut() {
                    *incomplete = true;
                }
                pushed
            }
        }
    }

    /// Run the query script with `args` and decode what it printed, else say
    /// why it could not answer.
    async fn read<T: DeserializeOwned>(&self, args: Vec<String>) -> Result<T, String> {
        let _turn = self.one_at_a_time.acquire().await;
        let script = process::script(&self.settings)?;
        let args: Vec<String> = std::iter::once("query".to_owned()).chain(args).collect();
        for program in process::interpreters(&self.settings) {
            let mut command = process::command(program, &script, &args);
            command.stdout(std::process::Stdio::piped());
            let output = match tokio::time::timeout(TIMEOUT, command.output()).await {
                Ok(Ok(output)) => output,
                Ok(Err(_)) => continue,
                Err(_) => return Err("the terminal did not answer in time".to_owned()),
            };
            if process::no_python_behind(program, output.status.code()) {
                continue;
            }
            if output.status.success() {
                return serde_json::from_slice(&output.stdout)
                    .map_err(|error| format!("unreadable answer: {error}"));
            }
            let said = String::from_utf8_lossy(&output.stderr);
            let why = said.lines().rev().find_map(report_for_line);
            return Err(why.map_or_else(
                || "the terminal could not be read".to_owned(),
                |report| report.headline,
            ));
        }
        Err("no Python interpreter was found".to_owned())
    }
}

fn candle(row: Row, interval_ms: i64) -> PluginCandleWire {
    let (open_time_ms, open, high, low, close, volume) = row;
    PluginCandleWire {
        open_time_ms,
        close_time_ms: open_time_ms.saturating_add(interval_ms - 1),
        open,
        high,
        low,
        close,
        volume,
        buy_volume: None,
        sell_volume: None,
        // The terminal counts ticks, not trades.
        trade_count: None,
    }
}
