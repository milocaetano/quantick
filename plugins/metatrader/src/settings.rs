//! What the user sets, as quantick hands it in the environment. The same three
//! facts the built-in feed takes from `[metatrader]`.

use std::collections::BTreeMap;

use quantick_feed_mt5::{DEFAULT_LISTEN_ADDR, SideMode};

/// Where each symbol's bridge dials, and how a print gets its side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Where a symbol without a port of its own is listened for.
    pub listen_addr: String,
    /// One port carries one symbol.
    pub ports: BTreeMap<String, u16>,
    pub side_mode: SideMode,
    /// What was set and could not be read, said to the user.
    pub problems: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            listen_addr: DEFAULT_LISTEN_ADDR.to_owned(),
            ports: BTreeMap::new(),
            side_mode: SideMode::TickRule,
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

#[cfg(test)]
#[path = "settings_tests.rs"]
mod settings_tests;
