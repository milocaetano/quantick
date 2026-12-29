//! `lock-decisions.jsonl`: every order a counting lock script was asked about.
//!
//! Contract: one row of JSON each, only ever added to. A decision holds the
//! question as the scripts read it, the closes of the day included, the bars of
//! each timeframe once, and for each lock its inputs, how many bars it read, its
//! answer and the SHA-256 of its text. That text stands once in the same file,
//! in a row of its own before the first decision that names it, so a file
//! explains itself. At [`MOST_BYTES`] the file becomes [`OLDER_FILE`], in place
//! of the one there, and a new one begins: no more than two are kept. A row half
//! written, as after a power loss, is ended before the next, and nothing here
//! reads one back as a decision. A write that fails is the caller's to say. Two
//! apps on one home write there by turns; should both find it full in the same
//! instant, the older file may be the shorter one.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::StoreError;

/// In the durable home, beside the list of the locks.
pub const FILE: &str = "lock-decisions.jsonl";
/// What was [`FILE`] before it.
pub const OLDER_FILE: &str = "lock-decisions.older.jsonl";
/// The most one of the two files holds, but for a single longer row.
pub const MOST_BYTES: u64 = 4 * 1024 * 1024;

/// What one lock was asked with and said, on one order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LockSaid {
    /// The file name it is known by.
    pub script: String,
    #[serde(skip)]
    pub source: Arc<str>,
    pub inputs: Value,
    /// How many of the decision's bars it read, by timeframe, the newest.
    pub reads: Value,
    /// What the trader answered its earlier questions, as it was told; left out
    /// while there is none.
    #[serde(skip_serializing_if = "none")]
    pub answers: Value,
    pub answer: Value,
    /// Until its answer was taken; none when it was not asked.
    pub took_us: Option<u64>,
}

fn none(answers: &Value) -> bool {
    answers.as_array().is_none_or(Vec::is_empty)
}

/// One order, and what every counting lock said of it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Decision {
    pub utc_ms: i64,
    /// Placed on a recording being played.
    pub replay: bool,
    pub question: Value,
    /// By timeframe, newest first: as many as the lock that reads most.
    pub bars: Value,
    pub locks: Vec<LockSaid>,
    /// What the locks together came to, and what became of the order.
    pub outcome: Value,
}

/// The file decisions are added to.
#[derive(Debug)]
pub struct LockDecisions {
    path: PathBuf,
    most: u64,
    /// The length it had after the last write here, and the texts it holds.
    known: Option<(u64, BTreeSet<String>)>,
}

impl LockDecisions {
    /// Decisions go to `path`; nothing is read or written yet.
    #[must_use]
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            most: MOST_BYTES,
            known: None,
        }
    }

    /// Add `decision`, with each text the file does not hold yet.
    ///
    /// # Errors
    ///
    /// This session writes no store, or the disk refused it: it is not kept.
    pub fn keep(&mut self, decision: &Decision) -> Result<(), StoreError> {
        let kept = self.add(decision);
        if kept.is_err() {
            // What the disk took of it is read again before the next.
            self.known = None;
        }
        kept.map_err(|error| StoreError::io("a lock decision could not be saved", error))
    }

    fn add(&mut self, decision: &Decision) -> std::io::Result<()> {
        crate::versioned_store::guard(&self.path)?;
        let hashes: Vec<String> = (decision.locks.iter())
            .map(|lock| format!("{:x}", Sha256::digest(lock.source.as_bytes())))
            .collect();
        let mut row = json!(decision);
        for (at, hash) in hashes.iter().enumerate() {
            row["locks"][at]["text"] = json!(hash);
        }
        let row = format!("{}\n", json!({ "decision": row }));
        let texts = |known: &BTreeSet<String>| {
            let mut new = BTreeSet::new();
            let mut rows = String::new();
            for (hash, lock) in hashes.iter().zip(&decision.locks) {
                if !known.contains(hash) && new.insert(hash.clone()) {
                    let text = json!({ "text": hash, "source": &*lock.source });
                    rows.push_str(&format!("{text}\n"));
                }
            }
            (rows, new)
        };
        let mut length = fs::metadata(&self.path).map_or(0, |file| file.len());
        let mut known = match self.known.take() {
            Some((then, known)) if then == length => known,
            // The first write of this run, or another window wrote there too.
            _ => read_texts(&self.path, length)?,
        };
        let (mut rows, mut new) = texts(&known);
        if length > 0 && length + (rows.len() + row.len()) as u64 > self.most {
            fs::rename(&self.path, self.path.with_file_name(OLDER_FILE))?;
            (length, known) = (0, BTreeSet::new());
            (rows, new) = texts(&known);
        }
        if length > 0 && !ends_a_row(&self.path)? {
            rows.insert(0, '\n');
        }
        rows.push_str(&row);
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.path)?;
        file.write_all(rows.as_bytes())?;
        known.append(&mut new);
        self.known = Some((length + rows.len() as u64, known));
        Ok(())
    }
}

/// The hashes of the texts `path` holds whole.
fn read_texts(path: &Path, length: u64) -> std::io::Result<BTreeSet<String>> {
    if length == 0 {
        return Ok(BTreeSet::new());
    }
    let bytes = fs::read(path)?;
    let rows = bytes.split(|byte| *byte == b'\n');
    let hash = |row: &[u8]| {
        let row: Value = serde_json::from_slice(row).ok()?;
        Some(row.get("text")?.as_str()?.to_owned())
    };
    Ok(rows
        .filter(|row| !row.starts_with(b"{\"decision\""))
        .filter_map(hash)
        .collect())
}

fn ends_a_row(path: &Path) -> std::io::Result<bool> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0];
    file.read_exact(&mut last)?;
    Ok(last == *b"\n")
}

#[cfg(test)]
#[path = "lock_decisions_tests.rs"]
mod tests;
