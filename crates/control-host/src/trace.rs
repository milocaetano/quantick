//! The durable control trace (contract §11): every accepted non-observe action
//! taken during a replay, ordered by logical replay time, so the replay plus
//! its trace reproduce the session — and a replay whose actions were not
//! recorded is not a deterministic fixture.
//!
//! The market recording stays immutable. The trace is a sidecar next to it,
//! one JSON object per line, appended intent-first: the dispatcher writes the
//! intent before the action changes state and the terminal result after. A
//! live session has no trace — it is not a fixture — and then [`ControlTrace`]
//! is [`NoTrace`], which records nothing and refuses nothing.

use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

use quantick_control::{
    canonical::{Sha256Digest, canonical_sha256},
    envelope::ActorKind,
    id::{CapabilityId, ErrorCode},
    wire::{ModuleRevision, WireU64},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const TRACE_VERSION: u32 = 1;
/// The sidecar's name beside a recording: `<session file>.control-trace.jsonl`.
pub const TRACE_SUFFIX: &str = ".control-trace.jsonl";

/// One trace line. `result_code` and `result_digest` are absent on the intent
/// line and present on the result line that follows it; a trace whose last
/// intent has no result is incomplete, and the replay it belongs to is not
/// fixture-eligible.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TraceEntry {
    pub trace_version: u32,
    /// Logical replay time: milliseconds since the session's first trade,
    /// in the recording's own clock. Wall-clock time never enters.
    pub replay_elapsed_ms: i64,
    pub sequence: WireU64,
    pub actor_kind: ActorKind,
    pub client_name: String,
    pub capability_id: CapabilityId,
    pub capability_version: u32,
    pub canonical_input: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_revisions: Vec<ModuleRevision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_code: Option<ErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_digest: Option<Sha256Digest>,
}

/// The port the dispatcher talks to. The replay feed supplies a file-backed
/// one while a session plays; a live tab supplies [`NoTrace`].
pub trait ControlTrace: Send {
    /// Record the intent before the action changes state. A failure here
    /// fails the action before dispatch, per contract §11.
    fn append_intent(&mut self, entry: &TraceEntry) -> Result<(), TraceError>;
    /// Record the terminal result of the intent with that sequence.
    fn append_result(&mut self, entry: &TraceEntry) -> Result<(), TraceError>;
}

/// A live session: no trace, no refusal.
pub struct NoTrace;

impl ControlTrace for NoTrace {
    fn append_intent(&mut self, _entry: &TraceEntry) -> Result<(), TraceError> {
        Ok(())
    }

    fn append_result(&mut self, _entry: &TraceEntry) -> Result<(), TraceError> {
        Ok(())
    }
}

/// The sidecar beside a recording, opened for append.
pub struct ReplayTraceFile {
    #[cfg(test)]
    path: PathBuf,
    file: File,
}

impl ReplayTraceFile {
    /// The sidecar path for a recording.
    pub fn path_for(session_path: &Path) -> PathBuf {
        let mut name = session_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        name.push_str(TRACE_SUFFIX);
        session_path.with_file_name(name)
    }

    /// Open (creating if absent) the sidecar for a recording.
    pub fn open(session_path: &Path) -> Result<Self, TraceError> {
        let path = Self::path_for(session_path);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|error| TraceError::Io(format!("open control trace: {error}")))?;
        Ok(Self {
            #[cfg(test)]
            path,
            file,
        })
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn append(&mut self, entry: &TraceEntry) -> Result<(), TraceError> {
        let mut line = serde_json::to_vec(entry)
            .map_err(|error| TraceError::Io(format!("encode control trace entry: {error}")))?;
        line.push(b'\n');
        self.file
            .write_all(&line)
            .and_then(|()| self.file.sync_data())
            .map_err(|error| TraceError::Io(format!("append control trace entry: {error}")))
    }
}

impl ControlTrace for ReplayTraceFile {
    fn append_intent(&mut self, entry: &TraceEntry) -> Result<(), TraceError> {
        self.append(entry)
    }

    fn append_result(&mut self, entry: &TraceEntry) -> Result<(), TraceError> {
        self.append(entry)
    }
}

/// The entries of a sidecar, read back for re-injection. A result pairs with
/// the latest unmatched intent of its sequence — intent-first append order
/// guarantees a result follows its own intent, and an older unfinished
/// intent that happens to share the sequence (a run that died between its
/// intent and its result) stays unfinished. An intent without a result makes
/// the trace incomplete, which the caller must treat as fixture-ineligible.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TraceReplay {
    /// Completed actions in replay-time order: the intent, carrying the
    /// result code its result line reported.
    pub completed: Vec<TraceEntry>,
    /// Sequences whose intent was written but whose result never was.
    pub incomplete: Vec<u64>,
    /// The highest sequence in the file, so a later run appending to it
    /// continues the numbering instead of reusing one.
    pub max_sequence: u64,
}

impl TraceReplay {
    /// Read a sidecar if one exists. A missing file is an empty, complete
    /// trace: the replay simply had no actions.
    pub fn load(session_path: &Path) -> Result<Self, TraceError> {
        let path = ReplayTraceFile::path_for(session_path);
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(TraceError::Io(format!("open control trace: {error}"))),
        };
        let mut intents: Vec<TraceEntry> = Vec::new();
        let mut completed = Vec::new();
        let mut max_sequence = 0u64;
        for (index, line) in BufReader::new(file).lines().enumerate() {
            let line =
                line.map_err(|error| TraceError::Io(format!("read control trace: {error}")))?;
            if line.trim().is_empty() {
                continue;
            }
            let entry: TraceEntry = serde_json::from_str(&line).map_err(|error| {
                TraceError::Malformed(format!("control trace line {}: {error}", index + 1))
            })?;
            if entry.trace_version != TRACE_VERSION {
                return Err(TraceError::Malformed(format!(
                    "control trace line {} has version {}, expected {TRACE_VERSION}",
                    index + 1,
                    entry.trace_version
                )));
            }
            max_sequence = max_sequence.max(entry.sequence.get());
            if entry.result_code.is_some() {
                if let Some(position) = intents
                    .iter()
                    .rposition(|intent| intent.sequence == entry.sequence)
                {
                    intents.remove(position);
                    completed.push(entry);
                }
            } else {
                intents.push(entry);
            }
        }
        completed.sort_by_key(|entry| (entry.replay_elapsed_ms, entry.sequence.get()));
        Ok(Self {
            completed,
            incomplete: intents.into_iter().map(|e| e.sequence.get()).collect(),
            max_sequence,
        })
    }

    pub fn is_complete(&self) -> bool {
        self.incomplete.is_empty()
    }
}

/// The canonical digest of a result value, as the trace records it.
pub fn result_digest(result: &Value) -> Option<Sha256Digest> {
    canonical_sha256(result).ok()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TraceError {
    Io(String),
    Malformed(String),
}

impl std::fmt::Display for TraceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(message) | Self::Malformed(message) => formatter.write_str(message),
        }
    }
}

#[cfg(test)]
#[path = "trace_tests.rs"]
mod trace_tests;
