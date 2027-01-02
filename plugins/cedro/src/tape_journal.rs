//! Day tape journal: every print the plugin sends, kept on disk per exact contract and Cedro
//! session date, so a reopened Quantick gets back each period it was open even when Cedro's
//! `GQT` snapshot is shorter than the day.
//!
//! **Contract:** one file per `(session date, contract)` under `<root>/<yyyymmdd>/<SYMBOL>.tape`;
//! a contract never reads another's file (`WINZ26` never feeds `WING27`). Lines are `P;ts;price;
//! qty;side;id;1` (a print; the last field closes the line, and older recordings hold a count
//! there) or `G;from_ms;to_ms` (a stretch nobody recorded). Writes are buffered and flushed at
//! most [`FLUSH_EVERY`] apart, so an abrupt close loses at most that much; a torn last line is
//! skipped on read. No recording is ever deleted.
//! A failing disk never stops the tape: the bridge logs and streams on.

use quantick_plugin_protocol::{PluginTradeSide, PluginTradeWire};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rust_decimal::Decimal;

use crate::coalesce::numeric_id;
use crate::take_over::{TapeDirs, bring_dir, copies};
use crate::time::CivilDate;

/// Longest a written print waits in memory: the most an abrupt close can lose.
pub const FLUSH_EVERY: Duration = Duration::from_secs(1);
/// Shortest unrecorded stretch worth marking, matching the host's `MIN_MARKED_GAP_MS`.
pub const MIN_GAP_MS: i64 = 5_000;

/// Market time between two recorded prints that no recording covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TapeGap {
    pub from_ms: i64,
    pub to_ms: i64,
}

/// What one contract's day file holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recorded {
    pub prints: Vec<PluginTradeWire>,
    pub gaps: Vec<TapeGap>,
}

/// The day's tape rebuilt from the journal and a fresh snapshot.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Merged {
    /// Every print once, oldest first: the backfill to send.
    pub trades: Vec<PluginTradeWire>,
    /// Snapshot prints the journal did not hold yet: append them.
    pub unrecorded: Vec<PluginTradeWire>,
    /// Every known unrecorded stretch, oldest first.
    pub gaps: Vec<TapeGap>,
    /// The stretch this merge found between the journal's end and the snapshot's start.
    pub new_gap: Option<TapeGap>,
}

/// Open day files of one bridge, flushed together.
pub struct TapeJournal {
    root: PathBuf,
    /// Where an earlier version recorded: read with `root`, never written.
    old: Option<PathBuf>,
    writers: BTreeMap<(CivilDate, String), BufWriter<File>>,
    last_flush: Instant,
    dirty: bool,
}

impl TapeJournal {
    /// A journal in `dirs.dir`, after bringing into it what `dirs.old` holds.
    pub fn open(dirs: TapeDirs, now: Instant) -> Self {
        if let Some(old) = &dirs.old {
            bring_dir(old, &dirs.dir);
        }
        Self {
            root: dirs.dir,
            old: dirs.old,
            writers: BTreeMap::new(),
            last_flush: now,
            dirty: false,
        }
    }

    fn path(&self, date: CivilDate, symbol: &str) -> PathBuf {
        file_in(&self.root, date, symbol)
    }

    fn writer(&mut self, date: CivilDate, symbol: &str) -> io::Result<&mut BufWriter<File>> {
        let path = self.path(date, symbol);
        match self.writers.entry((date, symbol.to_string())) {
            Entry::Occupied(open) => Ok(open.into_mut()),
            Entry::Vacant(slot) => {
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir)?;
                }
                let file = OpenOptions::new().create(true).append(true).open(path)?;
                Ok(slot.insert(BufWriter::new(file)))
            }
        }
    }

    /// Append `print` to `symbol`'s day file, flushing when [`FLUSH_EVERY`] has passed.
    pub fn append(
        &mut self,
        date: CivilDate,
        symbol: &str,
        print: &PluginTradeWire,
        now: Instant,
    ) -> io::Result<()> {
        let line = print_line(print);
        self.writer(date, symbol)?.write_all(line.as_bytes())?;
        self.dirty = true;
        self.flush_due(now)
    }

    /// Record an unrecorded stretch, flushed at once: it is rare and must survive.
    pub fn record_gap(&mut self, date: CivilDate, symbol: &str, gap: TapeGap) -> io::Result<()> {
        let line = format!("G;{};{}\n", gap.from_ms, gap.to_ms);
        let writer = self.writer(date, symbol)?;
        writer.write_all(line.as_bytes())?;
        writer.flush()
    }

    /// Flush every open file when [`FLUSH_EVERY`] has passed since the last flush.
    pub fn flush_due(&mut self, now: Instant) -> io::Result<()> {
        if !self.dirty || now.saturating_duration_since(self.last_flush) < FLUSH_EVERY {
            return Ok(());
        }
        self.flush_all(now)
    }

    /// Flush every open file now.
    pub fn flush_all(&mut self, now: Instant) -> io::Result<()> {
        for writer in self.writers.values_mut() {
            writer.flush()?;
        }
        self.last_flush = now;
        self.dirty = false;
        Ok(())
    }

    /// What `symbol`'s recordings of `date` hold, the old folder's and any copy kept
    /// beside the day file included; empty when there is none. A print may be listed once
    /// per file, which [`merge`] removes. Unreadable lines are skipped.
    pub fn load(&mut self, date: CivilDate, symbol: &str) -> io::Result<Recorded> {
        if let Some(writer) = self.writers.get_mut(&(date, symbol.to_string())) {
            writer.flush()?;
        }
        let (read, failed) = read_files(files_of(&self.root, self.old.as_deref(), date, symbol));
        if let Some(err) = failed {
            if read.is_empty() {
                return Err(err);
            }
            tracing::warn!(symbol = %symbol, error = %err, "A recording of this contract could not be read");
        }
        let mut recorded = Recorded::default();
        for bytes in read {
            add_lines(&mut recorded, &bytes);
        }
        Ok(recorded)
    }
}

fn file_in(root: &Path, date: CivilDate, symbol: &str) -> PathBuf {
    root.join(date.to_yyyymmdd()).join(format!("{symbol}.tape"))
}

/// Every file that may hold part of `symbol`'s `date`: the day file, the copies kept beside
/// it and an earlier version's.
pub(crate) fn files_of(
    root: &Path,
    old: Option<&Path>,
    date: CivilDate,
    symbol: &str,
) -> Vec<PathBuf> {
    let mut files = copies(&file_in(root, date, symbol));
    files.extend(old.map(|old| file_in(old, date, symbol)));
    files
}

/// The content of `files`, a copy that adds nothing left out, and why one could not be read.
pub(crate) fn read_files(files: Vec<PathBuf>) -> (Vec<Vec<u8>>, Option<io::Error>) {
    let mut read: Vec<Vec<u8>> = Vec::new();
    let mut failed = None;
    for file in files {
        match fs::read(file) {
            Ok(bytes) if read.iter().any(|one| one.starts_with(&bytes)) => {}
            Ok(bytes) => read.push(bytes),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => failed = Some(err),
        }
    }
    (read, failed)
}

/// Add the prints and gaps `bytes` holds; unreadable lines are skipped.
pub(crate) fn add_lines(recorded: &mut Recorded, bytes: &[u8]) {
    for line in String::from_utf8_lossy(bytes).lines() {
        if let Some(print) = parse_print(line) {
            recorded.prints.push(print);
        } else if let Some(gap) = parse_gap(line) {
            recorded.gaps.push(gap);
        }
    }
}

impl Drop for TapeJournal {
    fn drop(&mut self) {
        for writer in self.writers.values_mut() {
            let _ = writer.flush();
        }
    }
}

/// Merge the journal with a fresh snapshot: each print once, oldest first.
///
/// Prints match by `trade_id`, else by time, price, side and quantity. A snapshot that starts
/// [`MIN_GAP_MS`] or more after the journal's newest print leaves the stretch between them
/// unrecorded: that is `new_gap`.
pub fn merge(recorded: Recorded, snapshot: Vec<PluginTradeWire>) -> Merged {
    let journal_end = recorded.prints.iter().map(|p| p.timestamp_ms).max();
    let snapshot_start = snapshot.iter().map(|p| p.timestamp_ms).min();
    let new_gap = match (journal_end, snapshot_start) {
        (Some(from_ms), Some(to_ms)) if to_ms.saturating_sub(from_ms) >= MIN_GAP_MS => {
            Some(TapeGap { from_ms, to_ms })
        }
        _ => None,
    };
    let mut seen: BTreeSet<PrintKey> = BTreeSet::new();
    let mut trades = Vec::with_capacity(recorded.prints.len() + snapshot.len());
    for print in recorded.prints {
        if seen.insert(PrintKey::of(&print)) {
            trades.push(print);
        }
    }
    let mut unrecorded = Vec::new();
    for print in snapshot {
        if seen.insert(PrintKey::of(&print)) {
            unrecorded.push(print.clone());
            trades.push(print);
        }
    }
    trades.sort_by_key(|p| (p.timestamp_ms, numeric_id(p)));
    unrecorded.sort_by_key(|p| (p.timestamp_ms, numeric_id(p)));
    let mut gaps: Vec<TapeGap> = recorded.gaps.into_iter().chain(new_gap).collect();
    gaps.sort();
    gaps.dedup();
    Merged {
        trades,
        unrecorded,
        gaps,
        new_gap,
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PrintKey {
    Id(String),
    Shape(i64, Decimal, u8, Decimal),
}

impl PrintKey {
    fn of(print: &PluginTradeWire) -> Self {
        match &print.trade_id {
            Some(id) => Self::Id(id.clone()),
            None => Self::Shape(
                print.timestamp_ms,
                print.price.normalize(),
                side_code(print.side),
                print.quantity.normalize(),
            ),
        }
    }
}

fn side_code(side: PluginTradeSide) -> u8 {
    match side {
        PluginTradeSide::Buy => b'b',
        PluginTradeSide::Sell => b's',
        PluginTradeSide::Unknown => b'u',
    }
}

fn print_line(print: &PluginTradeWire) -> String {
    format!(
        "P;{};{};{};{};{};1\n",
        print.timestamp_ms,
        print.price,
        print.quantity,
        side_code(print.side) as char,
        print.trade_id.as_deref().unwrap_or(""),
    )
}

fn parse_print(line: &str) -> Option<PluginTradeWire> {
    let mut parts = line.strip_prefix("P;")?.split(';');
    let timestamp_ms = parts.next()?.parse().ok()?;
    let price = parts.next()?.parse().ok()?;
    let quantity = parts.next()?.parse().ok()?;
    let side = match parts.next()? {
        "b" => PluginTradeSide::Buy,
        "s" => PluginTradeSide::Sell,
        "u" => PluginTradeSide::Unknown,
        _ => return None,
    };
    let trade_id = Some(parts.next()?).filter(|id| !id.is_empty());
    // A line torn inside the id lacks the field after it.
    parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    Some(PluginTradeWire {
        timestamp_ms,
        price,
        quantity,
        side,
        trade_id: trade_id.map(str::to_string),
        deal_count: None,
    })
}

fn parse_gap(line: &str) -> Option<TapeGap> {
    let (from, to) = line.strip_prefix("G;")?.split_once(';')?;
    Some(TapeGap {
        from_ms: from.parse().ok()?,
        to_ms: to.parse().ok()?,
    })
}

#[cfg(test)]
#[path = "tape_journal_tests.rs"]
mod tape_journal_tests;
