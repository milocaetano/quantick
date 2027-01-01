//! What is read from the terminal on demand: the symbol list and candles, each
//! one run of `quantick_plugin_query.py`, one at a time.

use std::sync::Arc;
use std::time::Duration;

use quantick_feed_mt5::report_for_line;
use quantick_plugin_kit::candles::CandleRequest;
use quantick_plugin_protocol::{Decimal, PluginCandleWire, PluginSymbolInfoWire, PluginToHostMsg};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::{OnceCell, Semaphore};
use tracing::warn;

use crate::{Settings, process};

/// A read still unanswered by then is killed.
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Symbols {
    symbols: Vec<PluginSymbolInfoWire>,
}

/// `(open ms, open, high, low, close, volume, trade count)`.
type Row = (i64, Decimal, Decimal, Decimal, Decimal, Decimal, u64);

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
    /// The list, once read: it is searched on every keystroke.
    symbols: Arc<OnceCell<Vec<PluginSymbolInfoWire>>>,
}

impl Terminal {
    pub(crate) fn new(settings: Settings) -> Self {
        Self {
            settings: Arc::new(settings),
            one_at_a_time: Arc::new(Semaphore::new(1)),
            symbols: Arc::default(),
        }
    }

    pub(crate) async fn symbols(&self) -> Result<&Vec<PluginSymbolInfoWire>, String> {
        let read = || async {
            let answer: Symbols = self.read(vec!["symbols".to_owned()]).await?;
            Ok(answer.symbols)
        };
        self.symbols.get_or_try_init(read).await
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
    let (open_time_ms, open, high, low, close, volume, trades) = row;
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
        trade_count: Some(trades),
    }
}
