//! Out-of-process provider plugin host for Quantick Plugin Protocol v1.
//!
//! **Owner & contract:** This crate owns the loopback NDJSON transport,
//! child-process supervision ([`supervisor`]), multiplexed session routing
//! ([`hub`]), the execution session ([`mod@exec_session`]), and wire-to-domain translation for
//! plugin feeds (`docs/plugins/PROTOCOL.md`). It is consumed only by `quantick-feed`, and
//! depends strictly downward on `quantick-engine`, `quantick-orderbook`, and
//! `quantick-sources`.

// Panic hygiene, ahead of the workspace: crates/guards/src/panic_hygiene.rs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod child_console;
mod child_settings;
mod deal_tally;
mod error;
pub mod exec_session;
pub mod hub;
mod process_end;
#[cfg(test)]
mod session_end_tests;
pub mod supervisor;
mod tape_cache;
mod tape_out;
mod unread;

pub use child_console::hide_console;
pub use child_settings::{ChildSettingsSource, set_child_settings};
pub use error::PluginError;
pub use exec_session::{ExecSession, SILENCE_LIMIT_MS, SendRefused, SessionEvent, exec_session};
pub use hub::{
    BOOK_EVENT_CHANNEL_CAPACITY, PluginNotice, PluginSessionHub, PluginSubscription,
    SubscriberCommand,
};
pub use process_end::may_still_run;
pub use quantick_sources::plugin::{
    HostToPluginMsg, PLUGIN_MANIFEST_SCHEMA_V1, PLUGIN_PROTOCOL_VERSION_V1, PluginBookCoverage,
    PluginBookLevelWire, PluginCandleWire, PluginCapabilitiesWire, PluginCapabilityKind,
    PluginDataMode, PluginManifest, PluginNoticeLevel, PluginSymbolInfoWire, PluginToHostMsg,
    PluginTradeSide, PluginTradeWire, validate_plugin_id,
};
pub use supervisor::{
    HANDSHAKE_TIMEOUT, LaunchOptions, MAX_LINE_BYTES, PluginHello, SHUTDOWN_GRACE_TIMEOUT,
    SessionReader, SessionTransport, SessionWriter, SupervisedProcess, connect_accepted_stream,
    generate_secret_hex, plugin_data_path, set_data_home,
};

/// Parse one NDJSON line received from a provider plugin.
///
/// # Errors
///
/// Returns the JSON parse error when `line` is not a valid [`PluginToHostMsg`].
pub fn parse_plugin_line(line: &str) -> Result<PluginToHostMsg, serde_json::Error> {
    serde_json::from_str(line.trim())
}

/// Encode one host-to-plugin command as a single NDJSON line (without trailing
/// newline).
///
/// # Errors
///
/// Returns the JSON serialization error if `msg` cannot be serialized.
pub fn encode_host_line(msg: &HostToPluginMsg) -> Result<String, serde_json::Error> {
    serde_json::to_string(msg)
}

/// Honest unconfigured-plugin notice helper when no installed manifest is
/// available for a requested plugin feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginHostPlaceholder {
    symbol: String,
}

impl PluginHostPlaceholder {
    /// Create an unconfigured notice helper for `symbol`.
    #[must_use]
    pub fn new(symbol: impl Into<String>) -> Self {
        Self {
            symbol: symbol.into(),
        }
    }

    /// The symbol this placeholder was created for.
    #[must_use]
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Honest operator-facing headline and next step when no installed plugin
    /// manifest is configured.
    #[must_use]
    pub fn attention_message(&self) -> (String, String) {
        (
            format!("Provider plugin host for {} is not configured", self.symbol),
            "Install and enable a provider plugin for this feed, or select a built-in venue."
                .to_string(),
        )
    }
}
