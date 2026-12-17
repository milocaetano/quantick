//! `session.set_aside_files.read`: the store files this session set aside or
//! refused, the facts the launch toast sums up in one line.
//!
//! Both read `quantick_stores::versioned_store::records`, so the toast and
//! this read cannot disagree about what happened to a file.

use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{OBSERVE_PERMISSION_ID, READ, Spec};
use quantick_stores::versioned_store::{self, SetAside, SetAsideKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_control_wire::session::MODULE_ID;

pub const SET_ASIDE_FILES_CAPABILITY_ID: &str = "session.set_aside_files.read";

/// The read takes nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetAsideFilesInput {}

/// What became of one store file.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SetAsideFileKind {
    /// Unusable: renamed to an `.unreadable-N` name, the store opened on defaults.
    SetAside,
    /// A newer quantick wrote it: kept in place, writes to it refused.
    NewerKept,
    /// Unusable and could not be renamed: kept in place, writes refused.
    NotMoved,
}

/// One store file set aside or refused this session.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, JsonSchema)]
pub struct SetAsideFile {
    /// The store file's path.
    pub path: String,
    pub kind: SetAsideFileKind,
    /// The format version found; only for `newer_kept`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    /// Where the file was moved; only for `set_aside`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<String>,
    /// The one-line text the launch toast shows for it.
    pub notice: String,
}

/// The files, ordered by path; empty when nothing was set aside.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, JsonSchema)]
pub struct SetAsideFilesResult {
    pub files: Vec<SetAsideFile>,
}

fn file(record: SetAside) -> SetAsideFile {
    let text = |path: &std::path::Path| path.to_string_lossy().into_owned();
    let (kind, version, renamed_to) = match &record.kind {
        SetAsideKind::SetAside { renamed_to } => {
            (SetAsideFileKind::SetAside, None, Some(text(renamed_to)))
        }
        SetAsideKind::NewerKept { version } => (SetAsideFileKind::NewerKept, Some(*version), None),
        SetAsideKind::NotMoved => (SetAsideFileKind::NotMoved, None, None),
    };
    SetAsideFile {
        path: text(&record.path),
        kind,
        version,
        renamed_to,
        notice: record.notice,
    }
}

impl<H: ?Sized> Call<H> for SetAsideFilesInput {
    type Input = Self;
    type Answer = SetAsideFilesResult;

    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: SET_ASIDE_FILES_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Read the store files set aside this session",
        description: "Lists the store files this session set aside or refused, ordered by path, as the launch toast says: kind set_aside (unusable, renamed to an .unreadable-N name, renamed_to names it, the store opened on defaults), newer_kept (a newer quantick wrote it, version is the format found; kept in place, never written) or not_moved (unusable and could not be renamed; kept in place, never written). Each entry carries the toast's one-line notice. Empty when nothing was set aside. Changes nothing.",
        permissions: &[OBSERVE_PERMISSION_ID],
        stale_input_safety: None,
        posture: READ,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        _: Self,
        _: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<SetAsideFilesResult, ControlError> {
        Ok(SetAsideFilesResult {
            files: versioned_store::records().into_iter().map(file).collect(),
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
    dock_call::<SetAsideFilesInput, _, _>(registry)
}

#[cfg(test)]
#[path = "set_aside_tests.rs"]
mod set_aside_tests;
