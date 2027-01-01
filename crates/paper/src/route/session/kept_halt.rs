//! The kill switch quantick keeps for a broker whose bridge keeps none: the
//! accounts it is for, in a file of its own. While the file is there the
//! switch is on at the next start, which sends nothing by itself; only the
//! trader's clear removes it. A press that named no account is for every one,
//! as is a file that does not read. Runs of quantick share the file.

use std::path::{Path, PathBuf};

use quantick_trading::broker::HaltedAccount;
use quantick_trading::{BrokerVenue, TradeMode};
use serde::{Deserialize, Serialize};

use super::{BrokerSession, RouteHost};
use crate::error::PaperError;

const VERSION: u32 = 1;
/// How long a write that failed waits before it is tried again.
const RETRY_MS: i64 = 5_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeptFile {
    version: u32,
    /// A press named no account yet, so it is for every one. An empty list
    /// means the same.
    #[serde(default)]
    unnamed: bool,
    accounts: Vec<HaltedAccount>,
}

impl KeptFile {
    fn of(unnamed: bool, accounts: Vec<HaltedAccount>) -> Self {
        Self {
            version: VERSION,
            unnamed: unnamed || accounts.is_empty(),
            accounts,
        }
    }
}

/// What is known of the file.
#[derive(Debug, Default)]
pub(super) struct Kept {
    /// The accounts this run stands for.
    mine: Vec<HaltedAccount>,
    /// An earlier run left it for every account, which only a clear ends.
    every: bool,
    /// A press of this run that has not named its account yet.
    owed: bool,
    /// What was last written, or tried.
    written: Option<KeptFile>,
    /// The file says every account by this run's write.
    said_unnamed: bool,
    /// Said while a halt of an earlier run stands.
    earlier: Option<String>,
    /// Said while the halt is not on the disk.
    unsaved: Option<String>,
    /// When the write that failed is tried again.
    retry_ms: i64,
    /// [`Self::earlier`] is still to be toasted.
    untold: bool,
}

impl Kept {
    /// What the file says for this run.
    fn stands_for(&self) -> KeptFile {
        KeptFile::of(self.every || self.owed, self.mine.clone())
    }
}

/// What `file` holds; `None` without one.
fn read(file: &Path) -> Result<Option<KeptFile>, PaperError> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PaperError::io(error)),
    };
    match toml::from_str::<KeptFile>(&text) {
        Ok(kept) if kept.version == VERSION => Ok(Some(KeptFile::of(kept.unnamed, kept.accounts))),
        Ok(kept) => Err(PaperError::unreadable(format!(
            "its version is {}",
            kept.version
        ))),
        Err(error) => Err(PaperError::unreadable(error.message())),
    }
}

fn write(file: &Path, kept: &KeptFile) -> Result<(), PaperError> {
    let text = toml::to_string(kept).map_err(PaperError::io)?;
    let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
    folder
        .and_then(|()| quantick_workspace::durable_file::replace(file, text))
        .map_err(PaperError::io)
}

/// Write `ours` beside what another run of quantick keeps in `file`: no
/// account leaves it. Its word for every account stays unless this run said
/// it (`said`), and a file that does not read becomes one for every account.
fn save(file: &Path, ours: &KeptFile, said: bool) -> Result<(), PaperError> {
    let all = match read(file) {
        Ok(None) => ours.clone(),
        Ok(Some(mut there)) => {
            let new = ours
                .accounts
                .iter()
                .filter(|one| !there.accounts.contains(one));
            let new: Vec<_> = new.cloned().collect();
            there.accounts.extend(new);
            KeptFile::of(ours.unnamed || (there.unnamed && !said), there.accounts)
        }
        Err(_) => KeptFile::of(true, ours.accounts.clone()),
    };
    write(file, &all)
}

impl BrokerSession {
    /// For a bridge that keeps no halt: quantick keeps it in `file`, and one
    /// left there by an earlier run stands from the start.
    #[must_use]
    pub fn kept_halt(mut self, file: PathBuf) -> Self {
        let found = read(&file);
        let there = found.as_ref().ok().cloned().flatten();
        let every = there.as_ref().is_none_or(|there| there.unnamed);
        let accounts = there.map(|there| there.accounts).unwrap_or_default();
        let earlier = match &found {
            Ok(None) => None,
            Ok(Some(_)) => {
                let way = if every {
                    "It names no account: press the kill switch again on this account, which \
                     closes its open positions, then clear it."
                } else {
                    "Then hold the row to clear it."
                };
                Some(format!(
                    "It stands from an earlier run: quantick closed nothing at this start, and \
                     what that run left open, unsent or unread is not known from it - check the \
                     broker's own terminal. {way}"
                ))
            }
            Err(why) => Some(format!(
                "The kill switch file could not be read ({why}), so entries are blocked: check \
                 the broker's own terminal, then press the kill switch again on this account, \
                 which closes its open positions, and clear it, or close quantick and delete {}.",
                file.display()
            )),
        };
        self.killed = earlier.is_some();
        // For no account by name, the venue holds every one.
        self.halted_on = if every { Vec::new() } else { accounts.clone() };
        self.kept = Some(Kept {
            every: self.killed && every,
            written: (self.killed).then(|| KeptFile::of(every, accounts.clone())),
            mine: accounts,
            untold: self.killed,
            earlier,
            ..Kept::default()
        });
        self.halt_file = Some(file);
        self
    }

    /// The account the venue names now.
    fn named_here(&self, host: &dyn RouteHost) -> Option<HaltedAccount> {
        let account = self.desk.venue(host).and_then(BrokerVenue::account);
        account.map(|facts| HaltedAccount {
            // A plugin's halt is for both modes of one login and server.
            trade_mode: TradeMode::Unknown,
            ..HaltedAccount::of(facts)
        })
    }

    /// Keep a press, right after it left: a slow disk delays no close.
    pub(super) fn keep_press(&mut self, host: &mut dyn RouteHost) {
        let here = self.named_here(host);
        let Some(kept) = &mut self.kept else {
            return;
        };
        kept.owed |= here.is_none();
        // Every press writes again, and is of this run.
        (kept.written, kept.earlier, kept.unsaved) = (None, None, None);
        if let Some(here) = here.filter(|here| !self.halted_on.contains(here)) {
            self.halted_on.push(here);
        }
        self.keep_halt(host);
    }

    /// Write what it is for once per change, and again after a failure.
    pub(super) fn keep_halt(&mut self, host: &mut dyn RouteHost) {
        let (here, now_ms) = (self.named_here(host), host.now_ms());
        let (Some(kept), Some(file)) = (&mut self.kept, &self.halt_file) else {
            return;
        };
        if std::mem::take(&mut kept.untold)
            && let Some(said) = &kept.earlier
        {
            host.toast(said.clone());
        }
        for account in &self.halted_on {
            if !kept.mine.contains(account) {
                kept.mine.push(account.clone());
            }
        }
        // The press that waited is made once the halt holds the account named.
        kept.owed &= !here.is_some_and(|here| self.halted_on.contains(&here));
        let ours = kept.stands_for();
        let due = kept.unsaved.is_some() && now_ms >= kept.retry_ms;
        if kept.written.as_ref() == Some(&ours) && !due {
            return;
        }
        let saved = save(file, &ours, kept.said_unnamed);
        kept.written = Some(ours.clone());
        let Err(why) = saved else {
            (kept.unsaved, kept.said_unnamed) = (None, ours.unnamed);
            return;
        };
        kept.retry_ms = now_ms.saturating_add(RETRY_MS);
        if kept.unsaved.is_some() {
            return;
        }
        let said = format!(
            "NOT SAVED: the kill switch is on, but it could not be written ({why}) - if \
             quantick closes, it will not stand at the next start."
        );
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "KILL_SWITCH_NOT_SAVED",
            path = %file.display(),
            action = "tried_again_until_saved_or_cleared",
            "{said}"
        );
        host.toast(said.clone());
        kept.unsaved = Some(said);
    }

    /// The trader's clear: the file goes first, or the switch stays on. What
    /// another run keeps there stays; whether something did.
    pub(super) fn drop_halt_file(&mut self) -> Result<bool, super::Refusal> {
        let Some(file) = &self.halt_file else {
            return Ok(false);
        };
        let ours = self.kept.as_ref().map(Kept::stands_for);
        // Standing for every account, this run leaves nothing behind.
        let others = match (ours.filter(|ours| !ours.unnamed), read(file)) {
            (Some(ours), Ok(Some(mut there))) => {
                there.accounts.retain(|one| !ours.accounts.contains(one));
                (there.unnamed || !there.accounts.is_empty()).then_some(there)
            }
            _ => None,
        };
        let done = match &others {
            Some(rest) => write(file, rest).is_ok(),
            None => std::fs::remove_file(file).map_or_else(
                |error| error.kind() == std::io::ErrorKind::NotFound,
                |()| true,
            ),
        };
        if !done {
            return Err(super::Refusal::HaltFileKept);
        }
        if let Some(kept) = &mut self.kept {
            *kept = Kept::default();
        }
        Ok(others.is_some())
    }

    /// Whether the halt that stands is an earlier run's, not pressed since.
    pub(super) fn restored(&self) -> bool {
        self.kept
            .as_ref()
            .is_some_and(|kept| kept.earlier.is_some())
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
