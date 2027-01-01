//! One subscribed symbol's tick bridge, kept running while nothing else feeds
//! its port: the built-in feed's rules.
//!
//! Only a port this plugin listens on gets a bridge, so none is ever pointed at
//! somebody else's. A bridge already connected, an Expert Advisor or one
//! started by hand, is left alone. After [`ATTEMPTS`] runs in a row that did not
//! stay connected, or with nothing to start, it says so once and goes on trying
//! quietly, at a slower pace: a terminal opened later brings the feed back.

use std::net::SocketAddr;
use std::time::Duration;

use quantick_feed_mt5::{
    BoundedLine, BoundedLineReader, BridgeSeverity, Mt5Status, report_for_line,
};
use quantick_plugin_protocol::{PluginNoticeLevel, PluginToHostMsg};
use tokio::process::ChildStderr;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tracing::info;

use crate::{Settings, process};

const ATTEMPTS: u32 = 5;

/// What the symbol's listener knows of its port.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Link {
    /// Where it listens, once it does.
    pub bound: Option<SocketAddr>,
    /// When the bridge now connected did.
    since: Option<Instant>,
    /// How long the last one that left had been.
    lasted: Duration,
    /// Bridges that have connected.
    sessions: u64,
}

impl Link {
    pub(crate) fn hear(&mut self, status: &Mt5Status) {
        match status {
            Mt5Status::Waiting { addr } => self.bound = addr.parse().ok(),
            Mt5Status::Connected { .. } => {
                self.since = Some(Instant::now());
                self.sessions += 1;
            }
            Mt5Status::Lost { .. } => {
                if let Some(since) = self.since.take() {
                    self.lasted = since.elapsed();
                }
            }
        }
    }

    /// Whether a bridge past the first `seen` connected and stayed `long`.
    fn stayed(&self, seen: u64, long: Duration) -> bool {
        let held = self.since.map_or(self.lasted, |since| since.elapsed());
        self.sessions > seen && held >= long
    }
}

/// What the user is told about a bridge.
struct Said {
    headline: String,
    step: Option<String>,
    /// The contract the terminal does not list.
    unlisted: Option<String>,
}

impl Said {
    fn new(headline: impl Into<String>, step: impl Into<String>) -> Self {
        Self {
            headline: headline.into(),
            step: Some(step.into()),
            unlisted: None,
        }
    }

    async fn send(&self, out: &mpsc::Sender<PluginToHostMsg>, symbol: &str) {
        let notice = PluginToHostMsg::Notice {
            level: PluginNoticeLevel::Attention,
            symbol: Some(symbol.to_owned()),
            headline: Some(self.headline.clone()),
            next_step: self.step.clone(),
            unlisted: self.unlisted.clone(),
        };
        // Nobody to tell once the session ended.
        let _ = out.send(notice).await;
    }
}

/// Keep `symbol`'s bridge running until the task is aborted.
pub(crate) async fn supervise(
    symbol: String,
    settings: Settings,
    mut link: watch::Receiver<Link>,
    out: mpsc::Sender<PluginToHostMsg>,
) {
    let (mut failures, mut seen) = (0, 0);
    loop {
        let silent = |link: &Link| link.bound.is_some() && link.since.is_none();
        if link.wait_for(silent).await.is_err() {
            return;
        }
        tokio::time::sleep(settings.grace).await;
        let before = *link.borrow();
        // One started by somebody else may have worked meanwhile.
        if before.stayed(seen, settings.stable) {
            (failures, seen) = (0, before.sessions);
        }
        let Some(addr) = before.bound.filter(|_| before.since.is_none()) else {
            continue;
        };
        let quiet = failures >= ATTEMPTS;
        let told = (!quiet).then_some(&out);
        let (said, nothing_to_start) = match run(&symbol, &settings, addr, told).await {
            Ok(said) => (said, false),
            Err(why) => (Some(why), true),
        };
        let after = *link.borrow();
        if after.stayed(before.sessions, settings.stable) {
            (failures, seen) = (0, after.sessions);
        } else if !quiet {
            failures = if nothing_to_start {
                ATTEMPTS
            } else {
                failures + 1
            };
            if failures >= ATTEMPTS {
                give_up(said).send(&out, &symbol).await;
            }
        }
        let slow = failures >= ATTEMPTS;
        tokio::time::sleep(if slow { settings.retry } else { settings.grace }).await;
    }
}

/// The last thing said of the bridge, with what happens from now on.
fn give_up(said: Option<Said>) -> Said {
    let mut said = said.unwrap_or_else(|| {
        let step = "Check that MetaTrader 5 is running and logged in.";
        Said::new("the MetaTrader bridge would not stay running", step)
    });
    let step = said.step.unwrap_or_default();
    said.step = Some(format!("{step} quantick keeps trying once a minute."));
    said
}

/// One bridge, start to exit: the last thing said of it, sent to `out` unless
/// `None`. `Err` is why there is nothing to start.
async fn run(
    symbol: &str,
    settings: &Settings,
    addr: SocketAddr,
    out: Option<&mpsc::Sender<PluginToHostMsg>>,
) -> Result<Option<Said>, Said> {
    let script = process::script(settings).map_err(|why| {
        let step = "Copy the plugin's bridge folder beside its program and check its settings.";
        Said::new(why, step)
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
        let (mut said, explained) = match child.stderr.take() {
            Some(stderr) => relay(symbol, stderr, out).await,
            None => (None, false),
        };
        let code = child.wait().await.ok().and_then(|status| status.code());
        if !explained && process::no_python_behind(program, code) {
            continue;
        }
        info!(%symbol, ?code, "the MetaTrader bridge exited");
        if !explained {
            let step = "Check that MetaTrader 5 is running and logged in.";
            let stopped = Said::new("the MetaTrader bridge stopped", step);
            if let Some(out) = out {
                stopped.send(out, symbol).await;
            }
            said = Some(stopped);
        }
        return Ok(said);
    }
    Err(Said::new(
        "quantick could not start the MetaTrader bridge",
        "Install Python and the MetaTrader5 package, or name the interpreter in the plugin's \
         settings.",
    ))
}

/// Log the bridge's lines and send `out` what the user should act on. The last
/// such, and whether one said why the bridge is about to exit.
async fn relay(
    symbol: &str,
    stderr: ChildStderr,
    out: Option<&mpsc::Sender<PluginToHostMsg>>,
) -> (Option<Said>, bool) {
    let (mut last, mut explained) = (None, false);
    let mut lines = BoundedLineReader::new(stderr);
    loop {
        let line = match lines.next_line().await {
            Ok(BoundedLine::Line(line)) => line,
            Ok(BoundedLine::Eof) | Err(_) => return (last, explained),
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
        let said = Said {
            headline: report.headline,
            step: report.next_step,
            unlisted: report.unlisted_symbol,
        };
        if let Some(out) = out {
            said.send(out, symbol).await;
        }
        last = Some(said);
    }
}

#[cfg(test)]
#[path = "supervise_tests.rs"]
mod supervise_tests;
