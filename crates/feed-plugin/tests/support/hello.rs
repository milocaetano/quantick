//! The hello a fake plugin peer opens its session with. Shared by
//! `quantick-feed-plugin`'s and `quantick-feed`'s tests, so a new field is
//! filled in here alone.

use quantick_feed_plugin::{
    PLUGIN_PROTOCOL_VERSION_V1, PluginCapabilitiesWire, PluginDataMode, PluginToHostMsg,
};

/// A Protocol v1, realtime, market-data hello from `plugin_id`.
pub fn hello(
    plugin_id: &str,
    secret: String,
    capabilities: PluginCapabilitiesWire,
) -> PluginToHostMsg {
    PluginToHostMsg::Hello {
        protocol: PLUGIN_PROTOCOL_VERSION_V1,
        plugin_id: plugin_id.to_string(),
        version: "0.1.0".to_string(),
        secret,
        data_mode: PluginDataMode::Realtime,
        capabilities,
        execution: None,
    }
}
