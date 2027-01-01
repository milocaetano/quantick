//! The kill switch quantick keeps for a broker whose bridge keeps none: the
//! accounts it is for, in a file of its own. While the file is there the
//! switch is on at the next start, which sends nothing by itself; only the
//! trader's clear removes it. A file that does not read blocks every entry.

use std::path::{Path, PathBuf};

use quantick_trading::broker::HaltedAccount;
use quantick_trading::{BrokerVenue, TradeMode};
use serde::{Deserialize, Serialize};

use super::{BrokerSession, RouteHost};
use crate::error::PaperError;

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeptFile {
    version: u32,
    /// None: pressed while no account was named, so it is for every one.
    accounts: Vec<HaltedAccount>,
}

/// What is known of the file.
#[derive(Debug)]
pub(super) struct Kept {
    /// The accounts last written, or tried.
    written: Option<Vec<HaltedAccount>>,
    /// Said while a halt of an earlier run stands.
    earlier: Option<String>,
    /// Said while the halt is not on the disk.
    unsaved: Option<String>,
    /// [`Self::earlier`] is still to be toasted.
    untold: bool,
}

/// The accounts in `file`; `None` without one.
fn read(file: &Path) -> Result<Option<Vec<HaltedAccount>>, PaperError> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PaperError::io(error)),
    };
    match toml::from_str::<KeptFile>(&text) {
        Ok(kept) if kept.version == VERSION => Ok(Some(kept.accounts)),
        Ok(kept) => Err(PaperError::unreadable(format!(
            "its version is {}",
            kept.version
        ))),
        Err(error) => Err(PaperError::unreadable(error.message())),
    }
}

fn write(file: &Path, accounts: &[HaltedAccount]) -> Result<(), PaperError> {
    let kept = KeptFile {
        version: VERSION,
        accounts: accounts.to_vec(),
    };
    let text = toml::to_string(&kept).map_err(PaperError::io)?;
    let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
    folder
        .and_then(|()| quantick_workspace::durable_file::replace(file, text))
        .map_err(PaperError::io)
}

impl BrokerSession {
    /// For a bridge that keeps no halt: quantick keeps it in `file`, and one
    /// left there by an earlier run stands from the start.
    #[must_use]
    pub fn kept_halt(mut self, file: PathBuf) -> Self {
        let found = read(&file);
        let earlier = match &found {
            Ok(None) => None,
            Ok(Some(_)) => Some(
                "It stands from an earlier run: quantick closed nothing at this start, and what \
                 that run left open, unsent or unread is not known from it - check the broker's \
                 own terminal, then hold the row to clear it."
                    .to_owned(),
            ),
            Err(why) => Some(format!(
                "The kill switch file could not be read ({why}), so entries are blocked: check \
                 the broker's own terminal, then press the kill switch again on this account and \
                 clear it, or close quantick and delete {}.",
                file.display()
            )),
        };
        self.killed = earlier.is_some();
        self.halted_on = found.as_ref().ok().cloned().flatten().unwrap_or_default();
        self.kept = Some(Kept {
            written: self.killed.then(|| self.halted_on.clone()),
            untold: self.killed,
            earlier,
            unsaved: None,
        });
        self.halt_file = Some(file);
        self
    }

    /// Put a press on the disk before the venue hears of it, for the account
    /// named now and those it stood for.
    pub(super) fn keep_press(&mut self, host: &mut dyn RouteHost) {
        if self.kept.is_none() {
            return;
        }
        let account = self.desk.venue(host).and_then(BrokerVenue::account);
        let here = account.map(|facts| HaltedAccount {
            // A plugin's halt is for both modes of one login and server.
            trade_mode: TradeMode::Unknown,
            ..HaltedAccount::of(facts)
        });
        if let Some(here) = here.filter(|here| !self.halted_on.contains(here)) {
            self.halted_on.push(here);
        }
        if let Some(kept) = &mut self.kept {
            // Every press writes again, and is of this run.
            (kept.written, kept.earlier) = (None, None);
        }
        self.keep_halt(host);
    }

    /// Write the accounts it is for, once per change, and say a failure.
    pub(super) fn keep_halt(&mut self, host: &mut dyn RouteHost) {
        let (Some(kept), Some(file)) = (&mut self.kept, &self.halt_file) else {
            return;
        };
        if std::mem::take(&mut kept.untold)
            && let Some(said) = &kept.earlier
        {
            host.toast(said.clone());
        }
        // An account leaves the file by the trader's clear alone.
        let mut all = kept.written.clone().unwrap_or_default();
        let new = self.halted_on.iter().filter(|one| !all.contains(one));
        all.extend(new.cloned().collect::<Vec<_>>());
        if kept.written.as_ref() == Some(&all) {
            return;
        }
        kept.unsaved = write(file, &all).err().map(|why| {
            format!(
                "NOT SAVED: the kill switch is on, but it could not be written ({why}) - if \
                 quantick closes, it will not stand at the next start."
            )
        });
        kept.written = Some(all);
        if let Some(said) = &kept.unsaved {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "KILL_SWITCH_NOT_SAVED",
                path = %file.display(),
                action = "stands_until_quantick_closes",
                "{said}"
            );
            host.toast(said.clone());
        }
    }

    /// The trader's clear: the file goes first, or the switch stays on.
    pub(super) fn drop_halt_file(&mut self) -> Result<(), super::Refusal> {
        let removed = self.halt_file.as_deref().map(std::fs::remove_file);
        if let Some(Err(error)) = removed
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(super::Refusal::HaltFileKept);
        }
        if let Some(kept) = &mut self.kept {
            (kept.written, kept.earlier, kept.unsaved) = (None, None, None);
        }
        Ok(())
    }

    /// What the notice says beside the switch while quantick keeps it.
    pub(super) fn kept_words(&self) -> impl Iterator<Item = &str> {
        let kept = self.kept.iter().filter(|_| self.killed);
        kept.flat_map(|kept| kept.earlier.iter().chain(&kept.unsaved))
            .map(String::as_str)
    }

    /// Whether the halt is on the disk; `None` where the bridge keeps it.
    pub(super) fn durable(&self) -> Option<bool> {
        self.kept.as_ref().map(|kept| kept.unsaved.is_none())
    }
}
