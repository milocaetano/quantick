//! `plugin.list`: the plugins built into this build, from [`crate::built_in`],
//! and those installed. `plugin.switch`: an installed folder of scripts, on or
//! off.

use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::authority::{
    COCKPIT_PERMISSIONS, DURABLE, PLUGIN_MODULE_ID, READ, Spec,
};
use quantick_stores::plugins::PluginRegistry;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::built_in::PLUGINS;
use crate::call::{Call, CallCx, CallSpec, dock_call, write_failed};
use crate::invalid;

pub const LIST_CAPABILITY_ID: &str = "plugin.list";
pub const SWITCH_CAPABILITY_ID: &str = "plugin.switch";
/// What a switch journals: the plugin and where it stands now.
pub const SWITCHED_EVENT_KIND: &str = "plugin.switched";

/// Takes nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginListInput {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PluginList {
    pub plugins: Vec<PluginView>,
    /// The plugin folders that could not be read, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PluginView {
    /// Never changes.
    pub id: String,
    /// The name the trader reads.
    pub name: String,
    pub version: String,
    /// One line, as its manifest says it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Whether an installed folder of scripts is switched on; absent for one
    /// `plugin.switch` does not switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// What it gives quantick: `top_bar`, a lamp and its card; `settings`, a
    /// form's rows; `calls`, the ones it sends; `storage`, the texts quantick
    /// keeps for it, which the `plugin.storage` calls read and change; `scripts`,
    /// a folder of scripts, listed as `<id>/<file>`; `program`, one that runs
    /// beside quantick and is set in the config file.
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
            title: "List the plugins",
            description: "Reads the plugins built into this build and the installed ones: each one's id, name, version and description, whether a folder of scripts is switched on, the doors it answers at and the calls its card and its settings may send, and the plugin folders that could not be read. strategy.script.list names the scripts of a folder. Changes nothing.",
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
        let installed = quantick_stores::plugins::root()
            .map(PluginRegistry::discover)
            .unwrap_or_default();
        Ok(listed(&installed))
    }
}

/// What `plugin.list` answers for `installed`.
#[must_use]
pub fn listed(installed: &PluginRegistry) -> PluginList {
    let texts = |texts: &[&str]| texts.iter().map(|text| (*text).to_owned()).collect();
    let built_in = PLUGINS.iter().map(|plugin| PluginView {
        id: plugin.id.to_owned(),
        name: plugin.name.to_owned(),
        version: plugin.version.to_owned(),
        description: String::new(),
        on: None,
        doors: texts(&plugin.doors()),
        calls: texts(plugin.calls),
    });
    let others = installed.installed().iter().map(|plugin| {
        let scripts = plugin.manifest.is_scripts();
        PluginView {
            id: plugin.manifest.id.clone(),
            name: plugin.manifest.name.clone(),
            version: plugin.manifest.version.clone(),
            description: plugin.manifest.description.clone(),
            on: scripts.then_some(plugin.enabled),
            doors: texts(&[if scripts { "scripts" } else { "program" }]),
            calls: Vec::new(),
        }
    });
    PluginList {
        plugins: built_in.chain(others).collect(),
        problems: installed.problems(),
    }
}

/// `plugin.switch`: which folder of scripts, and where it is to stand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginSwitchInput {
    /// The plugin's id in plugin.list.
    pub plugin: String,
    pub on: bool,
}

impl<H: ?Sized> Call<H> for PluginSwitchInput {
    type Input = Self;
    type Answer = Self;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: SWITCH_CAPABILITY_ID,
            module: PLUGIN_MODULE_ID,
            title: "Switch a plugin on or off",
            description: "Switches an installed folder of scripts on or off, also after a restart. Off hides its panel and takes its scripts out of the script and lock lists, an indicator menu's after a restart; a lock made from one and counting goes on refusing, from the text it saved. Nothing is loosened. Journaled as plugin.switched.",
            permissions: COCKPIT_PERMISSIONS,
            stale_input_safety: Some("The call says where the switch is to stand, not to flip it."),
            posture: DURABLE,
            pagination: None,
        },
        event: Some(SWITCHED_EVENT_KIND),
        replay: ReplayTrace::Excluded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        _: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Self, ControlError> {
        let root = quantick_stores::plugins::root();
        let folder = root.filter(|root| {
            let registry = PluginRegistry::discover(root);
            let found = registry.get(&input.plugin);
            found.is_some_and(|plugin| plugin.manifest.is_scripts())
        });
        let root = folder.ok_or_else(|| {
            invalid(format!(
                "`{}` is no installed folder of scripts; plugin.list says which have `on`",
                input.plugin
            ))
        })?;
        PluginRegistry::set_enabled(root, &input.plugin, input.on)
            .map_err(|error| write_failed("plugin_switch_unavailable", error.to_string()))?;
        Ok(input)
    }
}

/// Dock the read and the switch.
///
/// # Errors
///
/// The capability is already docked.
pub fn register<H: ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<PluginListInput, H, A>(registry)?;
    dock_call::<PluginSwitchInput, H, A>(registry)
}

#[cfg(test)]
#[path = "plugin_list_tests.rs"]
mod tests;
