//! `[broker.metatrader]`: executing on the logged-in MetaTrader 5 terminal,
//! and `[broker.plugins.<id>]`: executing through an installed plugin.
//!
//! Read and checked here; nothing in this crate acts on it. MetaTrader's venue
//! lives in `quantick-broker-mt5`, built by the application only when
//! `enabled` is on — a real-broker venue stays off until configuration
//! turns it on, and at most one is on per run.

use std::collections::BTreeMap;
use std::path::PathBuf;

use rust_decimal::Decimal;
use serde::Deserialize;

use super::MetaTraderSettings;
use super::broker_symbols::SymbolMap;
use super::split_host_port;
use crate::error::SourceError;

/// Brokers orders may be routed to (`[broker]` in the TOML). Absent, every
/// one of them is off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BrokerSettings {
    pub metatrader: MetaTraderBrokerSettings,
    /// Execution plugins by plugin id (`[broker.plugins.<id>]`).
    pub plugins: BTreeMap<String, PluginVenueSettings>,
}

/// A venue the configuration lets orders reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VenueGrant {
    MetaTrader,
    /// The execution plugin with this id.
    Plugin(String),
}

/// The grant for one execution plugin (`[broker.plugins.<id>]`). The broker's
/// own settings (address, account) live in the plugin's file, never here.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginVenueSettings {
    /// Whether the plugin may execute at all. Off by default.
    pub enabled: bool,
    /// Whether agents (the control plane, MCP) may place its orders. Off by
    /// default; even on, an agent can never arm a broker route.
    pub allow_agent_orders: bool,
    /// Whether the account is treated as real money whatever the plugin says.
    pub treat_as_real: bool,
    /// Whether an account that counts as real money takes entries and
    /// protective sets. Off by default: demo accounts only. A contest account
    /// and one of unread mode stay refused either way.
    pub allow_real_account: bool,
    /// How far past its stop price a protective stop's limit sits, in ticks of
    /// the execution symbol.
    pub stop_limit_offset_ticks: u32,
    /// Whether the chart's price is compared with the execution symbol's
    /// before an entry.
    pub price_check: bool,
    /// The widest gap that check accepts, in percent.
    pub max_price_gap_percent: Decimal,
    /// The SHA-256 the plugin's executable must have, as 64 hex digits in
    /// either case. Absent, it is not checked.
    pub binary_sha256: Option<String>,
    /// The plugin's own settings file, handed to it as `--config`.
    pub config: Option<PathBuf>,
    /// The contract each chart symbol trades.
    pub symbols: SymbolMap,
}

/// The MetaTrader 5 execution channel (`[broker.metatrader]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MetaTraderBrokerSettings {
    /// Whether broker routes may be offered at all. Off by default; on, the
    /// app still starts on the simulator and a route is the trader's pick.
    pub enabled: bool,
    /// The loopback port quantick listens on for the execution bridge.
    /// Bound on `127.0.0.1` only, whatever else is configured.
    pub exec_port: u16,
    /// Stamped on every order quantick sends; anything on the symbol with
    /// another magic is someone else's and is never touched. Never 0, which
    /// is the terminal's own hand.
    pub magic: u64,
    /// Slippage a market order accepts, in points.
    pub deviation_points: u32,
    /// Whether agents (the control plane, MCP) may place broker orders.
    /// Off by default; even on, an agent can never arm a broker route.
    pub allow_agent_orders: bool,
    /// The execution bridge to launch when a broker route is first asked
    /// for, as program plus arguments; `--port`, `--symbol`, `--magic`,
    /// `--deviation` and `--halt-file` are appended from the running app. Resolved and launched the way the
    /// tick bridge's `bridge_command` is. Empty starts nothing: the trader
    /// runs the bridge by hand.
    pub exec_bridge_command: Vec<String>,
    /// The execution bridge's kill-switch file: present, the bridge refuses
    /// entries and flattens its own exposure on every symbol until resumed.
    /// Unset: `kill-switch.halt` beside the trading lock's rules. A relative
    /// path is taken from the working directory, which the bridge inherits.
    pub halt_file: Option<PathBuf>,
}

/// The largest slippage the config accepts, in points. Past this a market
/// order is a limit-less sweep in all but name.
pub const MAX_DEVIATION_POINTS: u32 = 10_000;

/// The largest [`PluginVenueSettings::stop_limit_offset_ticks`]: past this the
/// limit no longer bounds the price a stop fills at.
const MAX_STOP_LIMIT_OFFSET_TICKS: u32 = 1_000;

/// The largest [`PluginVenueSettings::max_price_gap_percent`]: past this the
/// check no longer tells one contract from another.
const MAX_PRICE_GAP_PERCENT: Decimal = Decimal::TEN;

/// Hex digits in a SHA-256.
const SHA256_HEX_LEN: usize = 64;

impl Default for PluginVenueSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_agent_orders: false,
            treat_as_real: true,
            allow_real_account: false,
            stop_limit_offset_ticks: 40,
            price_check: true,
            max_price_gap_percent: Decimal::ONE,
            binary_sha256: None,
            config: None,
            symbols: SymbolMap::default(),
        }
    }
}

impl PluginVenueSettings {
    /// Check one grant; `key` is its table, for the message.
    fn validate(&self, key: &str) -> Result<(), SourceError> {
        if !(1..=MAX_STOP_LIMIT_OFFSET_TICKS).contains(&self.stop_limit_offset_ticks) {
            return Err(SourceError::invalid(format!(
                "{key}.stop_limit_offset_ticks is {}; it must be 1 to \
                 {MAX_STOP_LIMIT_OFFSET_TICKS}",
                self.stop_limit_offset_ticks
            )));
        }
        if self.max_price_gap_percent <= Decimal::ZERO
            || self.max_price_gap_percent > MAX_PRICE_GAP_PERCENT
        {
            return Err(SourceError::invalid(format!(
                "{key}.max_price_gap_percent is {}; it must be above 0 and at most \
                 {MAX_PRICE_GAP_PERCENT}",
                self.max_price_gap_percent
            )));
        }
        if let Some(hash) = &self.binary_sha256
            && (hash.len() != SHA256_HEX_LEN || !hash.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(SourceError::invalid(format!(
                "{key}.binary_sha256 must be {SHA256_HEX_LEN} hex digits"
            )));
        }
        if self.enabled && self.symbols.is_empty() {
            return Err(SourceError::invalid(format!(
                "{key}.symbols is empty, so the enabled plugin could trade no chart; map at \
                 least one symbol"
            )));
        }
        self.symbols.validate(&format!("{key}.symbols"))
    }
}

impl Default for MetaTraderBrokerSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            exec_port: 9180,
            magic: 7_710_001,
            deviation_points: 10,
            allow_agent_orders: false,
            exec_bridge_command: vec![
                "python".to_string(),
                "plugins/metatrader/bridge/quantick_bridge_exec.py".to_string(),
            ],
            halt_file: None,
        }
    }
}

impl BrokerSettings {
    fn enabled_venues(&self) -> impl Iterator<Item = VenueGrant> {
        let plugins = self.plugins.iter().filter(|(_, plugin)| plugin.enabled);
        let metatrader = self.metatrader.enabled.then_some(VenueGrant::MetaTrader);
        metatrader
            .into_iter()
            .chain(plugins.map(|(id, _)| VenueGrant::Plugin(id.clone())))
    }

    /// The venues orders may be routed to, MetaTrader first: at most it and
    /// one execution plugin, as [`Self::validate`] holds.
    #[must_use]
    pub fn granted_venues(&self) -> Vec<VenueGrant> {
        self.enabled_venues().collect()
    }

    /// The venue a launch chooses: MetaTrader when granted, else the plugin.
    #[must_use]
    pub fn launch_venue(&self) -> Option<VenueGrant> {
        self.enabled_venues().next()
    }

    /// Check the broker settings, against the feed listener's ports too: the
    /// execution port must not be one a tick bridge dials. The caller checks
    /// that each `plugins` key is a plugin id: the plugin module sits above
    /// this one.
    ///
    /// # Errors
    ///
    /// The message names the key and why it could never work.
    pub fn validate(&self, feed: &MetaTraderSettings) -> Result<(), SourceError> {
        let mt5 = &self.metatrader;
        if mt5.exec_port == 0 {
            return Err(SourceError::invalid(
                "broker.metatrader.exec_port is 0; that binds whatever the OS hands out, and \
                 the execution bridge has no way to dial it",
            ));
        }
        let feed_ports = split_host_port(&feed.listen_addr)
            .map(|(_, port)| port)
            .into_iter()
            .chain(feed.ports.values().copied());
        for port in feed_ports {
            if port == mt5.exec_port {
                return Err(SourceError::invalid(format!(
                    "broker.metatrader.exec_port {port} is also a [metatrader] feed port; \
                     the execution channel needs a port of its own"
                )));
            }
        }
        if mt5.magic == 0 {
            return Err(SourceError::invalid(
                "broker.metatrader.magic is 0, the magic of orders placed by hand at the \
                 terminal; pick a number no other program uses",
            ));
        }
        if mt5.deviation_points > MAX_DEVIATION_POINTS {
            return Err(SourceError::invalid(format!(
                "broker.metatrader.deviation_points is {} but at most {MAX_DEVIATION_POINTS} is \
                 accepted",
                mt5.deviation_points
            )));
        }
        for (id, plugin) in &self.plugins {
            plugin.validate(&format!("broker.plugins.{id}"))?;
        }
        let keys: Vec<String> = self
            .plugins
            .iter()
            .filter(|(_, plugin)| plugin.enabled)
            .map(|(id, _)| format!("broker.plugins.{id}.enabled"))
            .collect();
        if keys.len() > 1 {
            return Err(SourceError::invalid(format!(
                "{} are all true; one run takes one execution plugin, so leave one on",
                keys.join(" and ")
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "broker_tests.rs"]
mod tests;
