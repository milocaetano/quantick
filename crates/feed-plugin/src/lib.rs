//! Out-of-process provider plugin host for Quantick Plugin Protocol v1.
//!
//! **Owner & contract:** This crate owns the loopback NDJSON transport,
//! child-process supervision, and wire-to-domain translation for
//! `ProviderKind::Plugin` feeds (`docs/plugins/PROTOCOL.md`). It is consumed
//! only by `quantick-feed`, and depends strictly downward on `quantick-engine`,
//! `quantick-orderbook`, and `quantick-sources`.
//!
//! Stage 1 ships the behavior-free protocol re-exports, NDJSON framing helpers,
//! and [`PluginHostPlaceholder`] so later stages can implement process
//! supervision, multiplexing, and plugin discovery without touching hub files.

pub use quantick_sources::plugin::{
    HostToPluginMsg, PLUGIN_MANIFEST_SCHEMA_V1, PLUGIN_PROTOCOL_VERSION_V1, PluginBookLevelWire,
    PluginCandleWire, PluginCapabilitiesWire, PluginCapabilityKind, PluginDataMode, PluginManifest,
    PluginNoticeLevel, PluginSymbolInfoWire, PluginToHostMsg, PluginTradeSide, PluginTradeWire,
    validate_plugin_id,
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

/// Behavior-free placeholder for a plugin feed session before Stage 2 process
/// supervision is wired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginHostPlaceholder {
    symbol: String,
}

impl PluginHostPlaceholder {
    /// Create a placeholder host for `symbol`.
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

    /// Honest operator-facing headline and next step while plugin supervision
    /// is not yet active.
    #[must_use]
    pub fn attention_message(&self) -> (String, String) {
        (
            format!("Provider plugin host for {} is not active yet", self.symbol),
            "Plugin runtime supervision lands in Stage 2; select a built-in feed in the meantime."
                .to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_plugin_line_and_encode_host_line_roundtrip() {
        let ping_line = encode_host_line(&HostToPluginMsg::Ping { seq: 7 }).expect("encode ping");
        assert_eq!(ping_line, r#"{"type":"ping","seq":7}"#);

        let pong = parse_plugin_line("{\"type\":\"pong\",\"seq\":7}\n").expect("parse pong");
        assert_eq!(pong, PluginToHostMsg::Pong { seq: 7 });
    }

    #[test]
    fn placeholder_reports_symbol_and_honest_attention() {
        let placeholder = PluginHostPlaceholder::new("WINZ26");
        assert_eq!(placeholder.symbol(), "WINZ26");
        let (headline, next_step) = placeholder.attention_message();
        assert!(headline.contains("WINZ26"));
        assert!(!next_step.is_empty());
    }
}
