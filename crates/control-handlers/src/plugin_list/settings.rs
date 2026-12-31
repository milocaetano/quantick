//! `plugin.settings.read` and `plugin.settings.set`: what a plugin's manifest
//! declares its user sets, over `quantick_stores::plugin_settings`.
//!
//! Contract: no answer, refusal or journal row holds a secret, and no refusal
//! quotes what was sent. Only the trader's own hand sets anything of a plugin
//! that declares a secret or sends orders. [`PluginSettingsPort`] is what the shell
//! alone can do: the system's credential store, this process's environment and
//! the plugin's running process.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use quantick_control::error::{ControlError, codes};
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::authority::{
    COCKPIT_PERMISSIONS, DURABLE, PLUGIN_MODULE_ID, READ, Spec,
};
use quantick_sources::plugin::{
    PluginCapabilityKind, PluginManifest, Secret, SettingKind, SettingValue,
};
use quantick_stores::plugin_settings::{self as store, Change, SecretVault, Shown, Source};
use quantick_stores::plugins::{PluginRegistry, root};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::PluginFolders;
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call, write_failed};
use crate::invalid;
use crate::lend::{Family, Lend};

pub const READ_CAPABILITY_ID: &str = "plugin.settings.read";
pub const SET_CAPABILITY_ID: &str = "plugin.settings.set";
/// What a change journals: the plugin and the keys, never a value.
pub const SET_EVENT_KIND: &str = "plugin.settings_changed";

/// What only the shell can do for a plugin's settings.
pub trait PluginSettingsPort {
    /// The data folder a start of the plugin is told; `None` when it gets none.
    fn data_dir(&self, plugin: &str, install_dir: &Path) -> Option<PathBuf>;
    fn vault(&self) -> &dyn SecretVault;
    /// A variable of this process, which a plugin's start inherits.
    fn inherited(&self, name: &str) -> Option<String>;
    /// Stop the plugin's data process and reconnect every live tab on it once
    /// the process is gone; answers how many were reconnected.
    fn restart(&mut self, plugin: &str) -> usize;
}

/// The window's [`PluginSettingsPort`].
pub struct PluginProcesses;

impl Family for PluginProcesses {
    type Lent<'a> = Box<dyn PluginSettingsPort + 'a>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginSettingsReadInput {
    /// The plugin's id in plugin.list.
    pub plugin: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PluginSettings {
    pub plugin: String,
    /// Only the trader's own hand may set these.
    pub by_hand_only: bool,
    /// A change waits until quantick is started again.
    pub sends_orders: bool,
    /// In the manifest's order.
    pub settings: Vec<SettingView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SettingView {
    pub key: String,
    pub label: String,
    /// `text`, `secret`, `number`, `switch`, `choice`, `list` or `time`.
    #[schemars(with = "String")]
    pub kind: SettingKind,
    pub required: bool,
    pub advanced: bool,
    /// A change here asks for the secrets again.
    pub secret_destination: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// What the plugin does with nothing set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// Of a secret, and nothing else is said of it: whether a start gets one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_set: Option<bool>,
    /// Of the rest: `saved`, `inherited` (a variable of quantick's), `default`
    /// or `unset`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Of the rest: the value from that source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

/// `plugin.settings.set`. No `Debug`: it holds secrets.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginSettingsSetInput {
    /// The plugin's id in plugin.list.
    pub plugin: String,
    /// Values by key, none of them a secret or empty.
    #[serde(default)]
    pub set: BTreeMap<String, Value>,
    /// Secrets by key.
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,
    /// Keys whose saved value is removed.
    #[serde(default)]
    pub clear: Vec<String>,
    /// Keys whose stored secret is removed.
    #[serde(default)]
    pub clear_secrets: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PluginSettingsChanged {
    pub plugin: String,
    /// The keys that now stand otherwise than before.
    pub changed: Vec<String>,
    /// `reconnecting`: the process is stopped and `tabs` reconnect.
    /// `next_start`: nothing uses the plugin now.
    /// `quantick_restart`: it sends orders and is not restarted.
    /// `nothing_to_apply`: nothing changed.
    pub applies: String,
    pub tabs: usize,
    /// Secrets to be entered again for the new destination.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reenter_secrets: Vec<String>,
}

/// The installed plugin `id`, read now; the last read before a launch set the
/// folder.
fn installed<H: Lend<PluginFolders> + ?Sized>(
    host: &mut H,
    id: &str,
) -> Result<(PluginManifest, PathBuf), ControlError> {
    let now = root().map(PluginRegistry::discover);
    let shelf = host.lend();
    let registry = now
        .as_ref()
        .or(shelf.found.as_ref().map(|found| &found.plugins));
    registry
        .and_then(|registry| registry.get(id))
        .map(|plugin| (plugin.manifest.clone(), plugin.install_dir.clone()))
        .ok_or_else(|| invalid("no installed plugin of this id; plugin.list names them"))
}

fn data_dir(
    host: &dyn PluginSettingsPort,
    id: &str,
    install: &Path,
) -> Result<PathBuf, ControlError> {
    host.data_dir(id, install).ok_or_else(|| {
        write_failed(
            "plugin_settings_unavailable",
            "this plugin keeps no data folder, so it keeps no settings".to_owned(),
        )
    })
}

fn sends_orders(manifest: &PluginManifest) -> bool {
    (manifest.capabilities).contains(&PluginCapabilityKind::Execution)
}

fn by_hand_only(manifest: &PluginManifest) -> bool {
    let secret = |kind| kind == SettingKind::Secret;
    sends_orders(manifest) || manifest.settings.iter().any(|spec| secret(spec.kind))
}

fn wire(value: &SettingValue) -> Value {
    match value {
        SettingValue::Switch(on) => Value::from(*on),
        SettingValue::Number(number) => Value::from(*number),
        SettingValue::Text(text) => Value::from(text.clone()),
        SettingValue::List(items) => Value::from(items.clone()),
    }
}

fn setting_view(setting: store::Setting<'_>) -> SettingView {
    let spec = setting.spec;
    let (secret_set, source, value) = match setting.shown {
        Shown::Secret { set } => (Some(set), None, None),
        Shown::Value { source, value } => {
            let source = match source {
                Source::Saved => "saved",
                Source::Inherited => "inherited",
                Source::Default => "default",
                Source::Unset => "unset",
            };
            (None, Some(source.to_owned()), value.as_ref().map(wire))
        }
    };
    SettingView {
        key: spec.key.clone(),
        label: spec.label.clone(),
        kind: spec.kind,
        required: spec.required,
        advanced: spec.advanced,
        secret_destination: spec.secret_destination,
        min: spec.min,
        max: spec.max,
        unit: spec.unit.clone(),
        choices: spec.choices.clone(),
        default: spec.default.as_ref().map(wire),
        secret_set,
        source,
        value,
    }
}

impl<H> Call<H> for PluginSettingsReadInput
where
    H: Lend<PluginFolders> + Lend<PluginProcesses> + ?Sized,
{
    type Input = Self;
    type Answer = PluginSettings;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: READ_CAPABILITY_ID,
            module: PLUGIN_MODULE_ID,
            title: "Read a plugin's settings",
            description: "Reads what one installed plugin declares its user sets: each setting's key, label, kind and limits, the value and where it comes from (saved, inherited variable, the plugin's own default, unset), for a secret only whether it is set, the problems, and whether only the trader's hand may change them. Changes nothing.",
            permissions: &["observe"],
            stale_input_safety: None,
            posture: READ,
            pagination: None,
        },
        event: None,
        replay: ReplayTrace::Excluded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<PluginSettings, ControlError> {
        let (manifest, install) = installed(host, &input.plugin)?;
        let shell = Lend::<PluginProcesses>::lend(host);
        let data = data_dir(&*shell, &manifest.id, &install)?;
        let inherited = |name: &str| shell.inherited(name);
        let (settings, problems) =
            store::view(&manifest, &data, &install, shell.vault(), &inherited);
        Ok(PluginSettings {
            plugin: manifest.id.clone(),
            by_hand_only: by_hand_only(&manifest),
            sends_orders: sends_orders(&manifest),
            settings: settings.into_iter().map(setting_view).collect(),
            problems,
        })
    }
}

/// The change asked for; a key named twice and an empty value are refused.
fn asked(input: PluginSettingsSetInput) -> Result<Change, ControlError> {
    let mut change = Change::default();
    let mut named = BTreeSet::new();
    let mut once = |key: &str| match named.insert(key.to_owned()) {
        true => Ok(()),
        false => Err(invalid("a key is named twice")),
    };
    for (key, value) in input.set {
        once(&key)?;
        let empty = value.as_str() == Some("") || value.as_array().is_some_and(Vec::is_empty);
        let value = serde_json::from_value::<SettingValue>(value)
            .ok()
            .filter(|_| !empty)
            .ok_or_else(|| {
                invalid(
                    "`set` takes a switch, a whole number, a text or a list of texts, none of \
                     them empty: name a key in `clear` to remove it",
                )
            })?;
        change.values.insert(key, Some(value));
    }
    for (key, secret) in input.secrets {
        once(&key)?;
        let secret = Secret::new(secret.into_bytes());
        change.secrets.insert(key, Some(secret));
    }
    for key in input.clear {
        once(&key)?;
        change.values.insert(key, None);
    }
    for key in input.clear_secrets {
        once(&key)?;
        change.secrets.insert(key, None);
    }
    Ok(change)
}

impl<H> Call<H> for PluginSettingsSetInput
where
    H: Lend<PluginFolders> + Lend<PluginProcesses> + ?Sized,
{
    type Input = Self;
    type Answer = PluginSettingsChanged;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: SET_CAPABILITY_ID,
            module: PLUGIN_MODULE_ID,
            title: "Set a plugin's settings",
            description: "Changes several settings of one installed plugin at once: `set` and `clear` for values, `secrets` and `clear_secrets` for secrets, which go to the system's credential store and are never read back. A key left out stays. A value the plugin does not take changes nothing; a store that fails is answered with what was saved and what was not, and nothing is restarted. Only the trader's own hand sets anything of a plugin that declares a secret or sends orders (plugin_settings.by_hand_only). A market-data plugin is then stopped and its tabs reconnect; one that sends orders takes the change when quantick is started again. Journaled as plugin.settings_changed, by key.",
            permissions: COCKPIT_PERMISSIONS,
            stale_input_safety: Some(
                "The call says what each setting is to be, not how to move it.",
            ),
            posture: DURABLE,
            pagination: None,
        },
        event: Some(SET_EVENT_KIND),
        replay: ReplayTrace::Excluded,
    };

    /// The decoder's words may quote a secret.
    fn undecoded(_: ControlError) -> ControlError {
        invalid("the input does not fit plugin.settings.set; its schema says what it takes")
    }

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<PluginSettingsChanged, ControlError> {
        let (manifest, install) = installed(host, &input.plugin)?;
        if by_hand_only(&manifest) && !cx.by_hand() {
            let mut refused = ControlError::known(
                codes::PERMISSION_DENIED,
                "only the trader's own hand sets a plugin that declares a secret or sends orders",
                false,
            );
            let code = serde_json::json!({ "code": "plugin_settings.by_hand_only" });
            refused.context.details = Some(code);
            return Err(refused);
        }
        let change = asked(input)?;
        // What the plugin does not take is the caller's to correct, not a
        // store to try again.
        store::check(&manifest, &change).map_err(invalid)?;
        let mut shell = Lend::<PluginProcesses>::lend(host);
        let data = data_dir(&*shell, &manifest.id, &install)?;
        let applied = {
            let inherited = |name: &str| shell.inherited(name);
            let vault = shell.vault();
            store::apply(&manifest, &data, &install, vault, &inherited, change)
                .map_err(|error| write_failed("plugin_settings_not_saved", error.to_string()))?
        };
        let (applies, tabs) = if applied.changed.is_empty() {
            ("nothing_to_apply", 0)
        } else if sends_orders(&manifest) {
            ("quantick_restart", 0)
        } else {
            match shell.restart(&manifest.id) {
                0 => ("next_start", 0),
                tabs => ("reconnecting", tabs),
            }
        };
        Ok(PluginSettingsChanged {
            plugin: manifest.id,
            changed: applied.changed,
            applies: applies.to_owned(),
            tabs,
            reenter_secrets: applied.reenter,
        })
    }
}

/// Dock the two calls.
pub(super) fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<PluginFolders> + Lend<PluginProcesses> + ?Sized,
    A: JournalAccess,
{
    dock_call::<PluginSettingsReadInput, H, A>(registry)?;
    dock_call::<PluginSettingsSetInput, H, A>(registry)
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
