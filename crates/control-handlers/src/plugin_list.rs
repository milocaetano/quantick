//! `plugin.list`: the plugins built into this build, from [`crate::built_in`],
//! the built-in market providers and the installed plugins. `plugin.switch`: a
//! provider or an installed plugin, on or off. What a plugin's user sets is in
//! [`settings`].

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::authority::{
    COCKPIT_PERMISSIONS, DURABLE, PLUGIN_MODULE_ID, READ, Spec,
};
use quantick_sources::plugin::PluginCapabilityKind;
use quantick_stores::plugins::{PluginRegistry, named_providers, root};
use quantick_workspace::market_list::PluginMissing;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::built_in::PLUGINS;
use crate::call::{Call, CallCx, CallSpec, dock_call, write_failed};
use crate::invalid;
use crate::lend::{Family, Lend};
use crate::lock_script::{Files, files_of};
use crate::script_strategy::{LibraryListing, listing, scan};

pub mod settings;
use settings::PluginProcesses;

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
    /// Whether a market provider or an installed plugin is switched on; absent
    /// for one `plugin.switch` does not switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// What it gives quantick: `top_bar`, a lamp and its card; `settings`, a
    /// form's rows; `calls`, the ones it sends; `storage`, the texts quantick
    /// keeps for it, which the `plugin.storage` calls read and change; `feed`,
    /// one more feed of an installed plugin, switched by itself; `scripts`,
    /// a folder of scripts, listed as `<id>/<file>`; `program`, one that runs
    /// beside quantick and is set in the config file; `market_data` and
    /// `execution`, a provider built into quantick.
    pub doors: Vec<String>,
    /// The calls its card and its settings may send, by id.
    pub calls: Vec<String>,
    /// It declares settings, which `plugin.settings.read` reads.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settings: bool,
    /// A broker a configured feed names that nothing here answers for: its
    /// feeds cannot stream until its folder is put in the plugins folder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_installed: bool,
}

/// A row for each provider of `named` that nothing of `registry` answers for.
fn not_installed<'a>(
    registry: &'a PluginRegistry,
    named: &'a [(String, String)],
) -> impl Iterator<Item = PluginView> + 'a {
    let absent = named.iter().filter(|(id, _)| {
        let missing = registry.missing(id);
        missing.is_some_and(|missing| missing.why != PluginMissing::Off)
    });
    absent.map(|(id, name)| PluginView {
        id: id.clone(),
        name: name.clone(),
        version: String::new(),
        description: String::new(),
        on: None,
        doors: Vec::new(),
        calls: Vec::new(),
        settings: false,
        not_installed: true,
    })
}

/// A screen's files by name and text, or why they did not read.
pub type ScreenFiles = Result<Vec<(String, String)>, Arc<std::io::Error>>;

/// One read of the plugin folders and script library, for the window's thread.
pub struct Folders {
    pub plugins: PluginRegistry,
    /// Each folder's screen files, by plugin id.
    pub screens: BTreeMap<String, ScreenFiles>,
    /// What became of the lock scripts' files.
    pub files: Files,
    /// The script library as `strategy.script.list` answers it.
    pub listing: LibraryListing,
}

impl Folders {
    /// Waits for the disk: never on the window's thread.
    #[must_use]
    pub fn read(library: Option<&str>) -> Self {
        let plugins = root().map(PluginRegistry::discover).unwrap_or_default();
        let shown = plugins.installed().iter();
        let shown = shown.filter(|p| !p.manifest.screen.is_empty());
        let screens = shown.map(|p| (p.manifest.id.clone(), p.screen_files().map_err(Arc::new)));
        let scan = scan(library);
        Self {
            screens: screens.collect(),
            listing: listing(library, &scan),
            files: files_of(scan),
            plugins,
        }
    }
}

/// The last [`Folders`] and the read under way, which whoever owns a thread
/// starts and takes in.
#[derive(Default)]
pub struct Shelf {
    pub found: Option<Folders>,
    pub asked: Option<Receiver<Folders>>,
}

/// The window's [`Shelf`].
pub struct PluginFolders;

impl Family for PluginFolders {
    type Lent<'a> = &'a mut Shelf;
}

impl<H: Lend<PluginFolders> + ?Sized> Call<H> for PluginListInput {
    type Input = Self;
    type Answer = PluginList;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: LIST_CAPABILITY_ID,
            module: PLUGIN_MODULE_ID,
            title: "List the plugins",
            description: "Reads the plugins built into this build and the installed ones: each one's id, name, version and description, whether a market provider or an installed plugin is switched on, the doors it answers at and the calls its card and its settings may send, the brokers a configured feed names that are not installed, and the plugin folders that could not be read. strategy.script.list names the scripts of a folder. Changes nothing.",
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
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<PluginList, ControlError> {
        let texts = |texts: &[&str]| texts.iter().map(|text| (*text).to_owned()).collect();
        let built_in = PLUGINS.iter().map(|plugin| PluginView {
            id: plugin.id.to_owned(),
            name: plugin.name.to_owned(),
            version: plugin.version.to_owned(),
            description: String::new(),
            on: None,
            doors: texts(&plugin.doors()),
            calls: texts(plugin.calls),
            settings: false,
            not_installed: false,
        });
        // Read here only before the first look has answered.
        let now;
        let installed = match &host.lend().found {
            Some(found) => &found.plugins,
            None => {
                now = root().map(PluginRegistry::discover).unwrap_or_default();
                &now
            }
        };
        let providers = installed.built_in().map(|(manifest, on)| {
            let execution = PluginCapabilityKind::Execution;
            let doors: &[&str] = match manifest.capabilities.contains(&execution) {
                true => &["market_data", "execution"],
                false => &["market_data"],
            };
            PluginView {
                id: manifest.id.clone(),
                name: manifest.name.clone(),
                version: manifest.version.clone(),
                description: String::new(),
                on: Some(on),
                doors: texts(doors),
                calls: Vec::new(),
                settings: false,
                not_installed: false,
            }
        });
        let others = installed.installed().iter().map(|plugin| {
            let scripts = plugin.manifest.is_scripts();
            PluginView {
                id: plugin.manifest.id.clone(),
                name: plugin.manifest.name.clone(),
                version: plugin.manifest.version.clone(),
                description: plugin.manifest.description.clone(),
                on: Some(plugin.enabled),
                doors: texts(&[if scripts { "scripts" } else { "program" }]),
                calls: Vec::new(),
                settings: !plugin.manifest.settings.is_empty(),
                not_installed: false,
            }
        });
        let feeds = installed.offered().map(|(plugin, feed, on)| PluginView {
            id: feed.id,
            name: feed.name,
            version: plugin.manifest.version.clone(),
            description: format!(
                "A feed of the {} plugin{}.",
                plugin.manifest.name,
                if plugin.enabled {
                    ""
                } else {
                    ", off with its plugin"
                }
            ),
            on: Some(on),
            doors: texts(&["feed"]),
            calls: Vec::new(),
            settings: false,
            not_installed: false,
        });
        let absent = not_installed(installed, named_providers());
        let listed = built_in.chain(providers).chain(others).chain(feeds);
        Ok(PluginList {
            plugins: listed.chain(absent).collect(),
            problems: installed.problems(),
        })
    }
}

/// `plugin.switch`: which plugin, and where it is to stand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginSwitchInput {
    /// The plugin's id in plugin.list.
    pub plugin: String,
    pub on: bool,
}

impl<H: Lend<PluginFolders> + ?Sized> Call<H> for PluginSwitchInput {
    type Input = Self;
    type Answer = Self;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: SWITCH_CAPABILITY_ID,
            module: PLUGIN_MODULE_ID,
            title: "Switch a plugin on or off",
            description: "Switches a built-in market provider, an installed plugin or one feed it offers on or off and keeps it so. A provider or a program plugin changes at the next start: off, its feeds are left out and nothing of it is started, orders included; on, the config file alone says what it may do. A folder of scripts changes at once: off hides its panel and takes its scripts out of the script and lock lists, an indicator menu's after a restart; a lock made from one and counting goes on refusing, from the text it saved. Nothing is loosened. Journaled as plugin.switched.",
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
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Self, ControlError> {
        let known = root().filter(|root| {
            let registry = PluginRegistry::discover(root);
            let mut built_in = registry.built_in();
            registry.answered(&input.plugin) || built_in.any(|(one, _)| one.id == input.plugin)
        });
        let root = known.ok_or_else(|| {
            invalid(format!(
                "`{}` cannot be switched; plugin.list says which have `on`",
                input.plugin
            ))
        })?;
        PluginRegistry::set_enabled(root, &input.plugin, input.on)
            .map_err(|error| write_failed("plugin_switch_unavailable", error.to_string()))?;
        // Said at once, and a read begun before the switch is dropped.
        let shelf = host.lend();
        let found = shelf.found.iter_mut();
        found.for_each(|found| found.plugins.switched(&input.plugin, input.on));
        shelf.asked = None;
        Ok(input)
    }
}

/// Dock the reads and the changes.
///
/// # Errors
///
/// The capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<PluginFolders> + Lend<PluginProcesses> + ?Sized,
    A: JournalAccess,
{
    dock_call::<PluginListInput, H, A>(registry)?;
    dock_call::<PluginSwitchInput, H, A>(registry)?;
    settings::register(registry)
}

#[cfg(test)]
#[path = "plugin_list_tests.rs"]
mod tests;
