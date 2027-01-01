//! One plugin session: dial quantick, say `hello`, then hand each request and
//! each venue report to the plugin until quantick says `shutdown` or goes away.

use std::time::{SystemTime, UNIX_EPOCH};

use quantick_plugin_protocol::{
    Decimal, HostToPluginMsg, PLUGIN_PROTOCOL_VERSION_V1, PluginCapabilitiesWire, PluginDataMode,
    PluginNoticeLevel, PluginToHostMsg,
};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::sync::mpsc::Receiver;
use tokio::task::JoinHandle;
use tracing::warn;

use crate::candles::CandleRequest;

/// The writing half of the session.
pub struct Host(OwnedWriteHalf);

impl Host {
    /// Writes one message as its line.
    ///
    /// # Errors
    /// Returns why quantick could not be written to.
    pub async fn send(&mut self, message: &PluginToHostMsg) -> Result<(), String> {
        let mut line = serde_json::to_string(message).map_err(|e| format!("encode: {e}"))?;
        line.push('\n');
        self.0
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("write to quantick: {e}"))
    }
}

/// What a data plugin does with a session. The session itself answers `ping`
/// and ends on `shutdown`.
#[allow(async_fn_in_trait)] // Only ever used with a concrete plugin.
pub trait Plugin {
    /// What the plugin's venue tasks say.
    type Report;

    /// A request other than `ping`, `fetch_ohlcv` and `shutdown`.
    async fn on_host(&mut self, message: HostToPluginMsg, host: &mut Host) -> Result<(), String>;

    /// A `fetch_ohlcv`, to be answered off the session loop.
    ///
    /// # Errors
    /// Ends the session.
    fn candles(&mut self, request: CandleRequest) -> Result<(), String>;

    /// A report of a venue task.
    async fn on_report(&mut self, report: Self::Report, host: &mut Host) -> Result<(), String>;
}

/// Who the plugin is, as `hello` says it.
pub struct Identity {
    pub plugin_id: &'static str,
    pub version: &'static str,
    pub capabilities: PluginCapabilitiesWire,
}

/// Serves one quantick session. `answers` carries what was fetched off the
/// loop. A venue that does not answer never delays a `pong`, as long as the
/// plugin gives every connection its own task.
///
/// # Errors
/// Returns why quantick could not be reached or written to.
pub async fn serve<P: Plugin>(
    host_addr: &str,
    token: String,
    identity: Identity,
    plugin: &mut P,
    mut reports: Receiver<P::Report>,
    mut answers: Receiver<PluginToHostMsg>,
) -> Result<(), String> {
    let stream = TcpStream::connect(host_addr)
        .await
        .map_err(|e| format!("connect to quantick at {host_addr}: {e}"))?;
    let _ = stream.set_nodelay(true);
    let (read, write) = stream.into_split();
    // Held across the loop: a read cancelled halfway must keep its bytes.
    let mut lines = BufReader::new(read).lines();
    let mut host = Host(write);
    host.send(&PluginToHostMsg::Hello {
        protocol: PLUGIN_PROTOCOL_VERSION_V1,
        plugin_id: identity.plugin_id.to_owned(),
        version: identity.version.to_owned(),
        secret: token,
        data_mode: PluginDataMode::Unknown,
        capabilities: identity.capabilities,
        execution: None,
    })
    .await?;

    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line.map_err(|e| format!("read from quantick: {e}"))? else {
                    return Ok(());
                };
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<HostToPluginMsg>(&line) {
                    Ok(HostToPluginMsg::Shutdown) => return Ok(()),
                    Ok(HostToPluginMsg::Ping { seq }) => {
                        host.send(&PluginToHostMsg::Pong { seq }).await?;
                    }
                    Ok(HostToPluginMsg::FetchOhlcv {
                        request_id,
                        symbol,
                        interval_ms,
                        span_ms,
                        before_ms,
                    }) => plugin.candles(CandleRequest {
                        request_id,
                        symbol,
                        interval_ms,
                        span_ms,
                        before_ms,
                    })?,
                    Ok(message) => plugin.on_host(message, &mut host).await?,
                    Err(error) => warn!(%error, "ignored a line from quantick"),
                }
            }
            Some(report) = reports.recv() => plugin.on_report(report, &mut host).await?,
            Some(message) = answers.recv() => host.send(&message).await?,
        }
    }
}

/// A spawned task, aborted when dropped.
pub struct Task(pub JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Now, in epoch milliseconds.
#[must_use]
pub fn wall_clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// A `notice` about one symbol.
#[must_use]
pub fn notice(level: PluginNoticeLevel, symbol: &str, headline: Option<String>) -> PluginToHostMsg {
    PluginToHostMsg::Notice {
        level,
        symbol: Some(symbol.to_owned()),
        headline,
        next_step: None,
        unlisted: None,
    }
}

/// A `quote_reference` naming only what a public venue gives: the price tick,
/// the day's open, or both.
#[must_use]
pub fn quote(
    symbol: &str,
    timestamp_ms: i64,
    tick_size: Option<Decimal>,
    day_open: Option<Decimal>,
) -> PluginToHostMsg {
    PluginToHostMsg::QuoteReference {
        symbol: symbol.to_owned(),
        timestamp_ms,
        prev_close: None,
        open: None,
        high: None,
        low: None,
        last: None,
        tick_size,
        data_mode: PluginDataMode::Unknown,
        day_open,
        valid_from_ms: None,
        valid_until_ms: None,
    }
}
