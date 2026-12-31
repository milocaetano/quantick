//! `plugin.settings.read` and `plugin.settings.set`: what a plugin's manifest
//! declares its user sets, over `quantick_stores::plugin_settings`.
//!
//! Contract: no answer, refusal or journal row holds a secret, and no refusal
//! quotes what was sent. Only the trader's own hand sets anything of a plugin
//! that declares a secret or sends orders. [`PluginSettingsPort`] is what the shell
//! alone can do: the system's credential store, this process's environment and
//! the plugin's running process. `plugin.settings.form` says which
//! plugin's form the window shows, and opens or closes it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use quantick_control::error::{ControlError, codes};
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::authority::{
    COCKPIT_PERMISSIONS, DURABLE, PLUGIN_MODULE_ID, READ, Spec, TRANSIENT,
};
use quantick_control_host::journal::NewEvent;
use quantick_sources::plugin::{
    PluginCapabilityKind, PluginManifest, Secret, SettingKind, SettingValue,
};
use quantick_stores::plugin_settings::{self as store, Change, Failed, SecretVault, Source};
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
pub const FORM_CAPABILITY_ID: &str = "plugin.settings.form";
/// What a change journals: the plugin and the keys, never a value.
pub const SET_EVENT_KIND: &str = "plugin.settings_changed";

/// What only the shell can do for a plugin's settings.
pub trait PluginSettingsPort {
    /// The data folder a start of the plugin is told; `None` when it gets none.
    fn data_dir(&self, plugin: &str, install_dir: &Path) -> Option<PathBuf>;
    fn vault(&self) -> &dyn SecretVault;
    /// A variable of this process, which a plugin's start inherits.
    fn inherited(&self, name: &str) -> Option<String>;
    /// The manifest and folder a plugin that was on at launch runs from.
    fn launched(&self, plugin: &str) -> Option<(PluginManifest, PathBuf)>;
    /// Stop the plugin's data process and reconnect every live tab on it once
    /// that stop is over; answers how many were reconnected.
    fn restart(&mut self, plugin: &str) -> usize;
    /// The window's settings form.
    fn form(&mut self) -> &mut FormSlot;
    /// Whether the open form has edits not saved yet.
    fn form_edited(&self) -> bool;
}

/// Which plugin's form the window is to show.
#[derive(Debug, Default)]
pub struct FormSlot {
    pub open: Option<String>,
    /// The drawer is still to be opened on it.
    pub raise: bool,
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

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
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

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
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
    #[schemars(with = "Option<Value>")]
    pub default: Option<SettingValue>,
    /// Of a secret: whether a start gets one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_set: Option<bool>,
    /// `saved`, `inherited` (a variable of quantick's), `default` or `unset`.
    /// Of a secret `saved` or `inherited`, and absent when none is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub source: Option<Source>,
    /// Of the rest: the value from that source. Never an inherited one, and
    /// only to the trader's hand where only the hand may set.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Value>")]
    pub value: Option<SettingValue>,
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

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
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

/// The plugin `id` as it was at launch, which is what runs; one not on then
/// is read now.
fn installed<H>(host: &mut H, id: &str) -> Result<(PluginManifest, PathBuf), ControlError>
where
    H: Lend<PluginFolders> + Lend<PluginProcesses> + ?Sized,
{
    let launched = Lend::<PluginProcesses>::lend(host).launched(id);
    if let Some(launched) = launched {
        return Ok(launched);
    }
    let now = root().map(PluginRegistry::discover);
    let shelf = Lend::<PluginFolders>::lend(host);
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

/// What an agent is told when its call would take the form from the user.
#[must_use]
pub fn form_in_use() -> ControlError {
    let mut refused = ControlError::invalid_request(
        "the user has unsaved edits in a plugin's settings form; it is theirs to close",
    );
    refused.context.details = Some(serde_json::json!({ "code": "plugin_settings.form_in_use" }));
    refused
}

/// Whether the plugin is one whose settings wait for quantick's restart.
#[must_use]
pub fn sends_orders(manifest: &PluginManifest) -> bool {
    (manifest.capabilities).contains(&PluginCapabilityKind::Execution)
}

fn by_hand_only(manifest: &PluginManifest) -> bool {
    let secret = |kind| kind == SettingKind::Secret;
    sends_orders(manifest) || manifest.settings.iter().any(|spec| secret(spec.kind))
}

fn setting_view(setting: store::Setting<'_>, values: bool) -> SettingView {
    let spec = setting.spec;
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
        default: spec.default.clone(),
        secret_set: setting.secret_set,
        source: setting.source,
        value: setting.value.filter(|_| values),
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
            description: "Reads what one installed plugin declares its user sets: each setting's key, label, kind and limits, where its value comes from (saved, inherited variable, the plugin's own default, unset) and the value, never an inherited one, and only to the trader's own hand where only it may set; for a secret only whether it is set and whether saved or inherited, the problems, and whether only the trader's hand may change them. Changes nothing.",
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
        cx: &mut CallCx<'_, A>,
    ) -> Result<PluginSettings, ControlError> {
        let (manifest, install) = installed(host, &input.plugin)?;
        let shell = Lend::<PluginProcesses>::lend(host);
        let data = data_dir(&*shell, &manifest.id, &install)?;
        let inherited = |name: &str| shell.inherited(name);
        let (settings, problems) =
            store::view(&manifest, &data, &install, shell.vault(), &inherited);
        let values = !by_hand_only(&manifest) || cx.by_hand();
        let settings = settings.into_iter();
        Ok(PluginSettings {
            plugin: manifest.id.clone(),
            by_hand_only: by_hand_only(&manifest),
            sends_orders: sends_orders(&manifest),
            settings: settings.map(|one| setting_view(one, values)).collect(),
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
            description: "Changes several settings of one installed plugin at once: `set` and `clear` for values, `secrets` and `clear_secrets` for secrets, which go to the system's credential store and are never read back. A key left out stays. A value the plugin does not take changes nothing. A typed secret counts as changed. A store that fails is answered with what was saved and what was not (plugin_settings_partly_saved when something was, which is journaled), and nothing is restarted. Only the trader's own hand sets anything of a plugin that declares a secret or sends orders (plugin_settings.by_hand_only). A market-data plugin is then stopped and its tabs reconnect; one that sends orders, once started, keeps what it was first handed until quantick is started again. Journaled as plugin.settings_changed, by key.",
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
        let mut shell = Lend::<PluginProcesses>::lend(host);
        let data = data_dir(&*shell, &manifest.id, &install)?;
        let applied = {
            let inherited = |name: &str| shell.inherited(name);
            let vault = shell.vault();
            store::apply(&manifest, &data, &install, vault, &inherited, change)
        };
        let applied = match applied {
            Ok(applied) => applied,
            // The caller's to correct, not a store to try again.
            Err(Failed::Refused(why)) => return Err(invalid(why)),
            Err(Failed::Store { saved, why }) if saved.is_empty() => {
                return Err(write_failed("plugin_settings_not_saved", why.to_string()));
            }
            Err(Failed::Store { saved, why }) => {
                let row = serde_json::json!({ "plugin": manifest.id, "changed": saved,
                    "partly": true });
                let row = NewEvent::by(PLUGIN_MODULE_ID, SET_EVENT_KIND, cx.actor, row);
                cx.access.record_event(row);
                let words = format!("partly saved: {why}");
                return Err(write_failed("plugin_settings_partly_saved", words));
            }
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

/// `plugin.settings.form`: open one plugin's form, close it, or neither.
#[derive(Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginSettingsFormInput {
    /// Open the form of this plugin, an id in plugin.list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// Close the form.
    #[serde(default)]
    pub close: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PluginSettingsForm {
    /// Whose form is open, if any.
    pub open: Option<String>,
}

impl<H> Call<H> for PluginSettingsFormInput
where
    H: Lend<PluginFolders> + Lend<PluginProcesses> + ?Sized,
{
    type Input = Self;
    type Answer = PluginSettingsForm;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: FORM_CAPABILITY_ID,
            module: PLUGIN_MODULE_ID,
            title: "Open a plugin's settings form",
            description: "Opens the settings form of the plugin named in `plugin`, in the drawer, or closes the open one with `close`; with neither, changes nothing. Answers whose form is open. The form is for the trader's hand: nothing is typed or saved through this call, and it says no value. plugin.settings.read says the fields.",
            permissions: COCKPIT_PERMISSIONS,
            stale_input_safety: Some("The call names the form that is to be open, not a toggle."),
            posture: TRANSIENT,
            pagination: None,
        },
        event: None,
        replay: ReplayTrace::Excluded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<PluginSettingsForm, ControlError> {
        let mut shell = Lend::<PluginProcesses>::lend(host);
        let kept = input.plugin.is_some() && input.plugin == shell.form().open;
        let takes = input.close || (input.plugin.is_some() && !kept);
        if takes && !cx.by_hand() && shell.form_edited() {
            return Err(form_in_use());
        }
        drop(shell);
        if let Some(plugin) = &input.plugin {
            if input.close {
                return Err(invalid("name a plugin to open, or `close`, not both"));
            }
            let (manifest, _) = installed(host, plugin)?;
            if manifest.settings.is_empty() {
                return Err(invalid("this plugin declares no settings"));
            }
        }
        let mut shell = Lend::<PluginProcesses>::lend(host);
        let slot = shell.form();
        if input.close {
            *slot = FormSlot::default();
        } else if let Some(plugin) = input.plugin {
            *slot = FormSlot {
                open: Some(plugin),
                raise: true,
            };
        }
        Ok(PluginSettingsForm {
            open: slot.open.clone(),
        })
    }
}

/// Dock the calls.
pub(super) fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<PluginFolders> + Lend<PluginProcesses> + ?Sized,
    A: JournalAccess,
{
    dock_call::<PluginSettingsReadInput, H, A>(registry)?;
    dock_call::<PluginSettingsSetInput, H, A>(registry)?;
    dock_call::<PluginSettingsFormInput, H, A>(registry)
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
