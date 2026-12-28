//! `plugin.storage.*`: the texts quantick keeps for a built-in plugin with the
//! storage door, read, written, changed and deleted by its id.
//!
//! What may be kept, and the file, are `quantick_stores::plugin_records`'.

use std::path::PathBuf;

use quantick_control::error::ControlError;
use quantick_control::registry::{IdempotencyPolicy, RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    COCKPIT_PERMISSION_ID, COCKPIT_PLUGIN_TEXTS_PERMISSION_ID, DURABLE, PLUGIN_MODULE_ID, READ,
    Spec,
};
use quantick_control_wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, journal};
use quantick_paper::plugin_api::plugin::Plugin;
use quantick_stores::StoreError;
use quantick_stores::plugin_records::{PluginRecords, file_name};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call, write_failed};
use crate::invalid;
use crate::lend::{Family, Lend};

pub const READ_CAPABILITY_ID: &str = "plugin.storage.read";
pub const WRITE_CAPABILITY_ID: &str = "plugin.storage.write";
pub const CHANGE_CAPABILITY_ID: &str = "plugin.storage.change";
pub const DELETE_CAPABILITY_ID: &str = "plugin.storage.delete";
/// What each journals: the plugin and the key, never the text.
pub const WRITTEN_EVENT_KIND: &str = "plugin.storage.written";
pub const CHANGED_EVENT_KIND: &str = "plugin.storage.changed";
pub const DELETED_EVENT_KIND: &str = "plugin.storage.deleted";

/// A change answers the words it replaces, so it asks for the read of them too.
const KEEP: &[&str] = &[
    COCKPIT_PERMISSION_ID,
    COCKPIT_PLUGIN_TEXTS_PERMISSION_ID,
    "observe.user_text",
];

/// The plugins' files: every call borrows the window's [`PluginFiles`].
pub struct PluginStorage;

impl Family for PluginStorage {
    type Lent<'a> = PluginFiles<'a>;
}

/// The plugins of this build, and where a file of the cockpit's home lives.
pub struct PluginFiles<'a> {
    pub plugins: &'a [Plugin],
    pub path: Box<dyn Fn(&str) -> PathBuf + 'a>,
}

impl PluginFiles<'_> {
    fn open(&self, id: &str) -> Result<PluginRecords, ControlError> {
        let plugin = self.plugins.iter().find(|plugin| plugin.id == id);
        let (name, storage) = plugin
            .and_then(|plugin| Some((plugin.name, plugin.storage?)))
            .ok_or_else(|| {
                invalid(format!(
                    "`{id}` is no plugin that keeps texts; plugin.list names the ones with the storage door"
                ))
            })?;
        PluginRecords::open(&(self.path)(&file_name(id)), name, storage).map_err(refused)
    }
}

/// Whose texts to read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageReadInput {
    /// The plugin's id in plugin.list.
    pub plugin: String,
    /// The one to read whole; without it only the keys are answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct StorageReadResult {
    /// Every key that has a text, in alphabetical order.
    pub keys: Vec<String>,
    /// The text under the key asked for; absent when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Why the file there was not used this session, and where it is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A text to keep.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageTextInput {
    /// The plugin's id in plugin.list.
    pub plugin: String,
    /// What the text is about: one line of at most 80 characters. The event
    /// journal names it.
    pub key: String,
    /// At most 1000 characters; the plugin may take less.
    pub text: String,
}

/// A text to delete.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageDeleteInput {
    /// The plugin's id in plugin.list.
    pub plugin: String,
    pub key: String,
}

/// The change is in the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct StorageKeptResult {
    pub plugin: String,
    pub key: String,
    /// The text that stood there before; writing it again brings it back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    /// Why the file there was not used this session, and where it is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// Outside a replay's trace: the texts are no part of a run.
const fn keeping(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    stale: &'static str,
    kind: &'static str,
) -> CallSpec {
    CallSpec {
        event: Some(kind),
        ..CallSpec::untraced(Spec {
            id,
            module: PLUGIN_MODULE_ID,
            title,
            description,
            permissions: KEEP,
            stale_input_safety: Some(stale),
            posture: DURABLE,
            pagination: None,
        })
    }
}

fn keep<H: Lend<PluginStorage> + ?Sized>(
    host: &mut H,
    plugin: String,
    key: String,
    act: impl FnOnce(&mut PluginRecords, &str) -> Result<Option<String>, StoreError>,
) -> Result<StorageKeptResult, ControlError> {
    let mut records = host.lend().open(&plugin)?;
    let was = act(&mut records, &key).map_err(refused)?;
    Ok(StorageKeptResult {
        plugin,
        key,
        was,
        problem: records.problem(),
    })
}

/// A disk that refused may be tried again, a file that must stay as it is may
/// not; the rest is the caller's to correct.
fn refused(refusal: StoreError) -> ControlError {
    match refusal {
        StoreError::Invalid(_) | StoreError::NotFound(_) => invalid(refusal),
        _ => ControlError {
            retryable: !matches!(refusal, StoreError::Refused(_)),
            ..write_failed("plugin_texts_unavailable", refusal.to_string())
        },
    }
}

fn named(answer: &Value) -> Value {
    json!({ "plugin": answer["plugin"], "key": answer["key"] })
}

impl<H: Lend<PluginStorage> + ?Sized> Call<H> for StorageReadInput {
    type Input = Self;
    type Answer = StorageReadResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: READ_CAPABILITY_ID,
        module: PLUGIN_MODULE_ID,
        title: "Read what a built-in plugin keeps",
        description: "Reads the texts quantick keeps for one built-in plugin whose doors in plugin.list have storage: every key, and the text under the key asked for. problem says when the file was damaged or a newer quantick's and what became of it. Changes no text.",
        permissions: &["observe", "observe.user_text"],
        stale_input_safety: None,
        posture: READ,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<StorageReadResult, ControlError> {
        let records = host.lend().open(&input.plugin)?;
        Ok(StorageReadResult {
            keys: records.kept().keys().cloned().collect(),
            text: (input.key).and_then(|key| records.kept().get(&key).cloned()),
            problem: records.problem(),
        })
    }
}

/// `plugin.storage.write`.
pub struct Write;

impl<H: Lend<PluginStorage> + ?Sized> Call<H> for Write {
    type Input = StorageTextInput;
    type Answer = StorageKeptResult;
    const SPEC: CallSpec = keeping(
        WRITE_CAPABILITY_ID,
        "Write a text a built-in plugin keeps",
        "Keeps a new text under a key for one built-in plugin whose doors in plugin.list have storage, also after a restart. A key that has one already is refused, and so is a text the plugin does not take, saying why. A full disk is said, and what was kept before stands. At most 2000 are kept for a plugin. No order, lock or chart reads them. Journaled as plugin.storage.written, without the text.",
        "The call names the key; one that has a text by then is refused.",
        WRITTEN_EVENT_KIND,
    );

    fn run<A: JournalAccess>(
        input: StorageTextInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<StorageKeptResult, ControlError> {
        let StorageTextInput { plugin, key, text } = input;
        keep(host, plugin, key, |records, key| {
            records.write(key, &text).map(|()| None)
        })
    }

    fn entry(_: Value, answer: &Value) -> Value {
        named(answer)
    }
}

/// `plugin.storage.change`.
pub struct Change;

impl<H: Lend<PluginStorage> + ?Sized> Call<H> for Change {
    type Input = StorageTextInput;
    type Answer = StorageKeptResult;
    const SPEC: CallSpec = keeping(
        CHANGE_CAPABILITY_ID,
        "Change a text a built-in plugin keeps",
        "Puts a text in the place of the one a built-in plugin keeps under a key; was answers the one before. A key that has none is refused, and so is a text the plugin does not take, saying why. Journaled as plugin.storage.changed, without the text.",
        "The call names the key and the whole text it wants there; was says what it replaced.",
        CHANGED_EVENT_KIND,
    );

    fn run<A: JournalAccess>(
        input: StorageTextInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<StorageKeptResult, ControlError> {
        let StorageTextInput { plugin, key, text } = input;
        keep(host, plugin, key, |records, key| {
            records.change(key, &text).map(Some)
        })
    }

    fn entry(_: Value, answer: &Value) -> Value {
        named(answer)
    }
}

impl<H: Lend<PluginStorage> + ?Sized> Call<H> for StorageDeleteInput {
    type Input = Self;
    type Answer = StorageKeptResult;
    const SPEC: CallSpec = keeping(
        DELETE_CAPABILITY_ID,
        "Delete a text a built-in plugin keeps",
        "Deletes the text a built-in plugin keeps under a key; was answers it, so plugin.storage.write can bring it back. A key that has none is refused. Journaled as plugin.storage.deleted, without the text.",
        "The call names the key; was says what it deleted.",
        DELETED_EVENT_KIND,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<StorageKeptResult, ControlError> {
        keep(host, input.plugin, input.key, |records, key| {
            records.delete(key).map(Some)
        })
    }

    fn entry(_: Value, answer: &Value) -> Value {
        named(answer)
    }
}

/// Dock the family.
///
/// # Errors
///
/// A capability is already docked.
pub fn register<H: Lend<PluginStorage> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<StorageReadInput, H, A>(registry)?;
    dock_call::<Write, H, A>(registry)?;
    dock_call::<Change, H, A>(registry)?;
    dock_call::<StorageDeleteInput, H, A>(registry)
}

/// Its sample names no plugin of any build, so it is refused and changes nothing.
const fn row(
    capability: &'static str,
    event: &'static str,
    applied_when: &'static str,
    input: &'static str,
) -> Readback {
    journal(
        capability,
        IdempotencyPolicy::Optional,
        event,
        "payload.key",
        applied_when,
        &[EVERY_OPTIONAL_TEST],
    )
    .replays(1, Expect::Stays, input)
}

/// How a client reconciles an interrupted call.
pub const READBACKS: &[Readback] = &[
    row(
        WRITE_CAPABILITY_ID,
        WRITTEN_EVENT_KIND,
        "an event after the pre-call cursor names the key written",
        r#"{"plugin": "none", "key": "a", "text": "b"}"#,
    ),
    row(
        CHANGE_CAPABILITY_ID,
        CHANGED_EVENT_KIND,
        "an event after the pre-call cursor names the key changed",
        r#"{"plugin": "none", "key": "a", "text": "b"}"#,
    ),
    row(
        DELETE_CAPABILITY_ID,
        DELETED_EVENT_KIND,
        "an event after the pre-call cursor names the key deleted",
        r#"{"plugin": "none", "key": "a"}"#,
    ),
];

#[cfg(test)]
#[path = "plugin_storage_tests.rs"]
mod tests;
