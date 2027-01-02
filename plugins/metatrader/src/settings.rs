//! What the user sets, as quantick hands it in the environment. The facts the
//! built-in feed takes from `[metatrader]`, and where the scripts are.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use quantick_feed_mt5::{DEFAULT_LISTEN_ADDR, SideMode};

/// Where each symbol's bridge dials, and how a print gets its side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Where a symbol without a port of its own is listened for.
    pub listen_addr: String,
    /// One port carries one symbol.
    pub ports: BTreeMap<String, u16>,
    pub side_mode: SideMode,
    /// Start the tick bridge for each subscribed symbol when none dials in.
    pub autostart: bool,
    /// The interpreter the scripts are run with.
    pub python: String,
    /// The folder of the scripts: `bridge` beside this program.
    pub bridge_dir: PathBuf,
    /// Where the scripts remember the broker's clock; theirs when `None`.
    pub clock_cache: Option<PathBuf>,
    /// How long a bridge started by somebody else has to dial in first, and
    /// the wait before one that ended is started again.
    pub grace: Duration,
    /// That wait once the bridge has failed too often.
    pub retry: Duration,
    /// How long a bridge stays connected to count as working.
    pub stable: Duration,
    /// What was set and could not be read, said to the user.
    pub problems: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            listen_addr: DEFAULT_LISTEN_ADDR.to_owned(),
            ports: BTreeMap::new(),
            side_mode: SideMode::TickRule,
            autostart: true,
            python: "python".to_owned(),
            bridge_dir: beside_this_program(),
            clock_cache: None,
            grace: Duration::from_secs(3),
            retry: Duration::from_secs(60),
            stable: Duration::from_secs(60),
            problems: Vec::new(),
        }
    }
}

impl Settings {
    /// Read the manifest's `env` names through `var`.
    #[must_use]
    pub fn read(var: impl Fn(&str) -> Option<String>) -> Self {
        let mut settings = Self::default();
        let set = |name| var(name).filter(|value| !value.trim().is_empty());
        if let Some(addr) = set("MT5_LISTEN_ADDR") {
            settings.listen_addr = addr.trim().to_owned();
        }
        for entry in set("MT5_PORTS").iter().flat_map(|list| list.split(',')) {
            let port = entry.split_once('=').and_then(|(symbol, port)| {
                let port = port.trim().parse::<u16>().ok()?;
                Some((symbol.trim(), port)).filter(|(symbol, _)| !symbol.is_empty())
            });
            match port {
                Some((symbol, port)) => {
                    settings.ports.insert(symbol.to_owned(), port);
                }
                None => settings
                    .problems
                    .push(format!("port '{entry}' is not SYMBOL=PORT")),
            }
        }
        match set("MT5_SIDE_SOURCE").as_deref().map(str::trim) {
            None | Some("tick_rule") => {}
            Some("flags") => settings.side_mode = SideMode::Flags,
            Some(other) => settings
                .problems
                .push(format!("side source '{other}' is not tick_rule or flags")),
        }
        match set("MT5_BRIDGE_AUTOSTART").as_deref().map(str::trim) {
            None | Some("true") => {}
            Some("false") => settings.autostart = false,
            Some(other) => settings
                .problems
                .push(format!("bridge autostart '{other}' is not true or false")),
        }
        if let Some(python) = set("MT5_PYTHON") {
            settings.python = python.trim().to_owned();
        }
        // The folder quantick gives this plugin to keep things in.
        settings.clock_cache =
            set("QUANTICK_PLUGIN_DATA_DIR").map(|dir| PathBuf::from(dir).join("mt5-clock.json"));
        settings
    }

    /// Where `symbol`'s bridge is listened for: its own port on the host of
    /// `listen_addr`, else `listen_addr`.
    #[must_use]
    pub fn listen_addr_for(&self, symbol: &str) -> String {
        match self.ports.get(symbol) {
            Some(port) => {
                let host = self.listen_addr.rsplit_once(':').map(|(host, _)| host);
                format!("{}:{port}", host.unwrap_or("127.0.0.1"))
            }
            None => self.listen_addr.clone(),
        }
    }
}

fn beside_this_program() -> PathBuf {
    let program = std::env::current_exe().unwrap_or_default();
    program.parent().unwrap_or(&program).join("bridge")
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod settings_tests;
