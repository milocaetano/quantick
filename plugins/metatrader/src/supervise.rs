//! One subscribed symbol's tick bridge, kept running while nothing else feeds
//! its port: the built-in feed's rules.
//!
//! Only a port this plugin listens on gets a bridge, so none is ever pointed at
//! somebody else's. A bridge already connected, an Expert Advisor or one
//! started by hand, is left alone. After [`ATTEMPTS`] runs in a row that never
//! connected, it stops and says so.

use std::net::SocketAddr;

use quantick_feed_mt5::{
    BoundedLine, BoundedLineReader, BridgeSeverity, Mt5Status, report_for_line,
};
use quantick_plugin_protocol::{PluginNoticeLevel, PluginToHostMsg};
use tokio::process::ChildStderr;
use tokio::sync::{mpsc, watch};
use tracing::info;

use crate::{Settings, process, wire};

const ATTEMPTS: u32 = 5;

/// What the symbol's listener knows of its port.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Link {
    /// Where it listens, once it does.
    pub bound: Option<SocketAddr>,
    connected: bool,
    /// Bridges that have connected.
    sessions: u64,
}

impl Link {
    pub(crate) fn hear(&mut self, status: &Mt5Status) {
        match status {
            Mt5Status::Waiting { addr } => self.bound = addr.parse().ok(),
            Mt5Status::Connected { .. } => {
                self.connected = true;
                self.sessions += 1;
            }
            Mt5Status::Lost { .. } => self.connected = false,
        }
    }
}

/// Keep `symbol`'s bridge running until the task is aborted.
pub(crate) async fn supervise(
    symbol: String,
    settings: Settings,
    mut link: watch::Receiver<Link>,
    out: mpsc::Sender<PluginToHostMsg>,
) {
    let mut failures = 0;
    while failures < ATTEMPTS {
        let silent = |link: &Link| link.bound.is_some() && !link.connected;
        if link.wait_for(silent).await.is_err() {
            return;
        }
        tokio::time::sleep(settings.grace).await;
        let before = *link.borrow();
        let Some(addr) = before.bound.filter(|_| !before.connected) else {
            failures = 0;
            continue;
        };
        if let Err((headline, step)) = run(&symbol, &settings, addr, &out).await {
            say(&out, &symbol, headline, Some(&step)).await;
            return;
        }
        let connected = link.borrow().sessions > before.sessions;
        failures = if connected { 0 } else { failures + 1 };
        tokio::time::sleep(settings.grace).await;
    }
    let step = format!(
        "quantick stopped starting it after {ATTEMPTS} attempts. See the bridge's own message in \
         the log, fix it, then reconnect the feed."
    );
    let headline = "the MetaTrader bridge would not stay running".to_owned();
    say(&out, &symbol, headline, Some(&step)).await;
}

async fn say(
    out: &mpsc::Sender<PluginToHostMsg>,
    symbol: &str,
    headline: String,
    step: Option<&str>,
) {
    // Nobody to tell once the session ended.
    let _ = out
        .send(wire::attention(Some(symbol), headline, step))
        .await;
}

/// One bridge, start to exit. `Err` is why none can ever be started.
async fn run(
    symbol: &str,
    settings: &Settings,
    addr: SocketAddr,
    out: &mpsc::Sender<PluginToHostMsg>,
) -> Result<(), (String, String)> {
    let script = process::script(settings).map_err(|why| {
        let step = "Copy the plugin's bridge folder beside its program, then reconnect.";
        (why, step.to_owned())
    })?;
    let mut args = vec![
        "--symbol".to_owned(),
        symbol.to_owned(),
        "--host".to_owned(),
        addr.ip().to_string(),
        "--port".to_owned(),
        addr.port().to_string(),
    ];
    if let Some(cache) = &settings.clock_cache {
        args.extend(["--clock-cache".to_owned(), cache.display().to_string()]);
    }
    for program in process::interpreters(settings) {
        let spawned = process::command(program, &script, &args).spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                info!(%program, %error, "could not start the bridge with this interpreter");
                continue;
            }
        };
        info!(%symbol, %program, pid = child.id(), "started a MetaTrader bridge");
        let explained = match child.stderr.take() {
            Some(stderr) => relay(symbol, stderr, out).await,
            None => false,
        };
        let code = child.wait().await.ok().and_then(|status| status.code());
        if !explained && process::no_python_behind(program, code) {
            continue;
        }
        info!(%symbol, ?code, "the MetaTrader bridge exited");
        if !explained {
            let headline = "the MetaTrader bridge stopped".to_owned();
            let step = "Check that MetaTrader 5 is running and logged in.";
            say(out, symbol, headline, Some(step)).await;
        }
        return Ok(());
    }
    Err((
        "quantick could not start the MetaTrader bridge".to_owned(),
        "Install Python and the MetaTrader5 package, or name the interpreter in the plugin's \
         settings, then reconnect."
            .to_owned(),
    ))
}

/// Log the bridge's lines and pass on what the user should act on. Whether one
/// said why the bridge is about to exit.
async fn relay(symbol: &str, stderr: ChildStderr, out: &mpsc::Sender<PluginToHostMsg>) -> bool {
    let mut explained = false;
    let mut lines = BoundedLineReader::new(stderr);
    loop {
        let line = match lines.next_line().await {
            Ok(BoundedLine::Line(line)) => line,
            Ok(BoundedLine::Eof) | Err(_) => return explained,
            Ok(BoundedLine::TooLong | BoundedLine::NotUtf8 { .. }) => continue,
        };
        info!(%symbol, %line, "bridge output");
        let Some(report) = report_for_line(&line) else {
            continue;
        };
        if report.severity != BridgeSeverity::Attention {
            continue;
        }
        explained |= report.ends_session;
        let notice = PluginToHostMsg::Notice {
            level: PluginNoticeLevel::Attention,
            symbol: Some(symbol.to_owned()),
            headline: Some(report.headline),
            next_step: report.next_step,
            unlisted: report.unlisted_symbol,
        };
        let _ = out.send(notice).await;
    }
}
