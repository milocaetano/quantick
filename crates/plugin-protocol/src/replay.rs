//! Downloading a replay day: the manifest's `[replay]` table and the answers
//! its command writes to stderr, one JSON object a line.
//!
//! **Contract:** quantick runs the command once per question, with `--symbol`,
//! `--out` and `--probe` or `--day` and `--context-sessions`, then `--<key>
//! <value>` for each [`ReplayAsk`] the user answered. A line that is not a
//! [`ReplayAnswer`] is a log line. Cancel kills the process.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What the command is called with, which an [`ReplayAsk::key`] may not name.
const OWN_ARGUMENTS: [&str; 5] = ["symbol", "out", "probe", "day", "context-sessions"];

/// The `[replay]` table: this plugin can download days to replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginReplay {
    /// The program to start and its arguments.
    pub command: Vec<String>,
}

/// One line the command says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "replay", rename_all = "snake_case")]
pub enum ReplayAnswer {
    /// The days held for `symbol`, ascending: the answer to `--probe`.
    Days {
        symbol: String,
        days: Vec<ReplayDay>,
    },
    /// Trades written so far, and bytes downloaded of how many, when known.
    Progress {
        trades: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_bytes: Option<u64>,
    },
    /// The minute candles before the day are written.
    Context {
        /// Trading days served.
        sessions: u32,
        /// Whether every session asked for was served.
        complete: bool,
    },
    /// The day is on disk, its trades at `tape`.
    Done { tape: PathBuf },
    /// The question could not be answered.
    Failed {
        /// What happened, in the user's words.
        headline: String,
        /// The one thing to do about it.
        #[serde(default)]
        fix: Option<String>,
        /// Every other day of this request would fail the same way.
        #[serde(default)]
        every_day: bool,
        /// A value only the user knows, asked on screen.
        #[serde(default)]
        ask: Option<ReplayAsk>,
    },
}

/// One day a symbol can be downloaded for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayDay {
    /// `YYYY-MM-DD`.
    pub day: String,
    /// The finest data the day has; `trades` is the only one.
    #[serde(default = "trades")]
    pub detail: String,
    /// The size of its download, when the source knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

fn trades() -> String {
    "trades".to_owned()
}

/// A question for the user, answered by picking one of `choices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayAsk {
    /// Passed back as `--<key> <value>`: `a-z`, `0-9` and `-`.
    pub key: String,
    pub label: String,
    /// Why it is asked.
    #[serde(default)]
    pub note: String,
    /// The first one is picked until the user picks another.
    pub choices: Vec<ReplayChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayChoice {
    pub value: String,
    pub label: String,
}

impl ReplayAsk {
    fn is_askable(&self) -> bool {
        let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        !self.key.is_empty()
            && !self.key.starts_with('-')
            && self.key.bytes().all(plain)
            && !OWN_ARGUMENTS.contains(&self.key.as_str())
            && !self.choices.is_empty()
    }
}

/// The most days, choices and characters of one text kept from an answer.
pub const MAX_DAYS: usize = 20_000;
const MAX_CHOICES: usize = 64;
const MAX_TEXT: usize = 300;

/// Cut `text` to its first [`MAX_TEXT`] characters.
fn clip(text: &mut String) {
    if let Some((end, _)) = text.char_indices().nth(MAX_TEXT) {
        text.truncate(end);
    }
}

impl ReplayAnswer {
    /// The command is not trusted: lists and texts are cut to a sane size, the
    /// newest days kept. A question quantick cannot pass back is dropped and
    /// the failure kept.
    #[must_use]
    pub fn checked(mut self) -> Self {
        match &mut self {
            Self::Days { days, .. } => {
                days.drain(..days.len().saturating_sub(MAX_DAYS));
            }
            Self::Failed {
                headline, fix, ask, ..
            } => {
                ask.take_if(|ask| !ask.is_askable());
                clip(headline);
                fix.iter_mut().for_each(clip);
                if let Some(ask) = ask {
                    ask.choices.truncate(MAX_CHOICES);
                    clip(&mut ask.label);
                    clip(&mut ask.note);
                    ask.choices.iter_mut().for_each(|one| clip(&mut one.label));
                }
            }
            _ => {}
        }
        self
    }
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod replay_tests;
