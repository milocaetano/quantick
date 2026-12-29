//! `plugin.list`: the plugins built into this build, from [`crate::built_in`].

use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::authority::{PLUGIN_MODULE_ID, READ, Spec};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::built_in::PLUGINS;
use crate::call::{Call, CallCx, CallSpec, dock_call};

pub const LIST_CAPABILITY_ID: &str = "plugin.list";

/// Takes nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginListInput {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PluginList {
    pub plugins: Vec<PluginView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PluginView {
    /// Never changes.
    pub id: String,
    /// The name the trader reads.
    pub name: String,
    pub version: String,
    /// What it gives quantick: `top_bar`, a lamp and its card; `settings`, a
    /// form's rows; `calls`, the ones it sends; `storage`, the texts quantick
    /// keeps for it, which the `plugin.storage` calls read and change.
    pub doors: Vec<String>,
    /// The calls its card and its settings may send, by id.
    pub calls: Vec<String>,
}

impl<H: ?Sized> Call<H> for PluginListInput {
    type Input = Self;
    type Answer = PluginList;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: LIST_CAPABILITY_ID,
            module: PLUGIN_MODULE_ID,
            title: "List the built-in plugins",
            description: "Reads the plugins built into this build: each one's id, name and version, the doors it answers at and the calls its card and its settings may send. A lock script is no plugin; trade.lock.script.answers lists those. Changes nothing.",
            permissions: &["observe"],
            stale_input_safety: None,
            posture: READ,
            pagination: None,
        },
        event: None,
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        _: Self,
        _: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<PluginList, ControlError> {
        let texts = |texts: &[&str]| texts.iter().map(|text| (*text).to_owned()).collect();
        let plugins = PLUGINS.iter().map(|plugin| PluginView {
            id: plugin.id.to_owned(),
            name: plugin.name.to_owned(),
            version: plugin.version.to_owned(),
            doors: texts(&plugin.doors()),
            calls: texts(plugin.calls),
        });
        Ok(PluginList {
            plugins: plugins.collect(),
        })
    }
}

/// Dock the read.
///
/// # Errors
///
/// The capability is already docked.
pub fn register<H: ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<PluginListInput, _, _>(registry)
}

#[cfg(test)]
#[path = "plugin_list_tests.rs"]
mod tests;
