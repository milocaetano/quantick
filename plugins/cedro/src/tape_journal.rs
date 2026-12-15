//! Day tape journal: every print the plugin sends, kept on disk per exact contract and Cedro
//! session date, so a reopened Quantick gets back each period it was open even when Cedro's
//! `GQT` snapshot is shorter than the day.
//!
//! **Contract:** one file per `(session date, contract)` under `<root>/<yyyymmdd>/<SYMBOL>.tape`;
//! a contract never reads another's file (`WINZ26` never feeds `WING27`). Lines are `P;ts;price;
//! qty;side;id;deals` (a print) or `G;from_ms;to_ms` (a stretch nobody recorded). Writes are
//! buffered and flushed at most [`FLUSH_EVERY`] apart, so an abrupt close loses at most that
//! much; a torn last line is skipped on read. The newest [`KEEP_DAYS`] session dates are kept.
//! A failing disk never stops the tape: the bridge logs and streams on.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rust_decimal::Decimal;

use crate::plugin_wire::PluginTradeWire;
use crate::protocol::Aggressor;
use crate::time::{CivilDate, parse_yyyymmdd};

/// Session dates kept on disk; older day folders are deleted when the journal opens.
pub const KEEP_DAYS: usize = 5;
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
    writers: BTreeMap<(CivilDate, String), BufWriter<File>>,
    last_flush: Instant,
    dirty: bool,
}

impl TapeJournal {
    /// A journal under `root`, pruning day folders beyond the newest [`KEEP_DAYS`].
    pub fn open(root: PathBuf, now: Instant) -> Self {
        if let Err(err) = prune(&root) {
            tracing::warn!(root = %root.display(), error = %err, "Tape journal prune failed");
        }
        Self {
            root,
            writers: BTreeMap::new(),
            last_flush: now,
            dirty: false,
        }
    }

    fn path(&self, date: CivilDate, symbol: &str) -> PathBuf {
        self.root
            .join(date.to_yyyymmdd())
            .join(format!("{symbol}.tape"))
    }

    fn writer(&mut self, date: CivilDate, symbol: &str) -> io::Result<&mut BufWriter<File>> {
        let key = (date, symbol.to_string());
        if !self.writers.contains_key(&key) {
            let path = self.path(date, symbol);
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let file = OpenOptions::new().create(true).append(true).open(path)?;
            self.writers.insert(key.clone(), BufWriter::new(file));
        }
        Ok(self.writers.get_mut(&key).expect("just inserted"))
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

    /// What `symbol`'s day file holds; empty when there is none. Unreadable lines are skipped.
    pub fn load(&mut self, date: CivilDate, symbol: &str) -> io::Result<Recorded> {
        if let Some(writer) = self.writers.get_mut(&(date, symbol.to_string())) {
            writer.flush()?;
        }
        let file = match File::open(self.path(date, symbol)) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Recorded::default()),
            Err(err) => return Err(err),
        };
        let mut recorded = Recorded::default();
        for line in BufReader::new(file).lines() {
            let line = line?;
            if let Some(print) = parse_print(&line) {
                recorded.prints.push(print);
            } else if let Some(gap) = parse_gap(&line) {
                recorded.gaps.push(gap);
            }
        }
        Ok(recorded)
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

/// The journal folder: `CEDRO_TAPE_DIR`, else `tapes` beside the plugin executable.
pub fn default_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CEDRO_TAPE_DIR") {
        return Some(PathBuf::from(dir));
    }
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("tapes"))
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

fn numeric_id(print: &PluginTradeWire) -> u64 {
    print
        .trade_id
        .as_deref()
        .and_then(|id| id.parse().ok())
        .unwrap_or(u64::MAX)
}

fn side_code(side: Aggressor) -> u8 {
    match side {
        Aggressor::Buy => b'b',
        Aggressor::Sell => b's',
        Aggressor::Unknown => b'u',
    }
}

fn print_line(print: &PluginTradeWire) -> String {
    format!(
        "P;{};{};{};{};{};{}\n",
        print.timestamp_ms,
        print.price,
        print.quantity,
        side_code(print.side) as char,
        print.trade_id.as_deref().unwrap_or(""),
        print.deal_count.unwrap_or(1),
    )
}

fn parse_print(line: &str) -> Option<PluginTradeWire> {
    let mut parts = line.strip_prefix("P;")?.split(';');
    let timestamp_ms = parts.next()?.parse().ok()?;
    let price = parts.next()?.parse().ok()?;
    let quantity = parts.next()?.parse().ok()?;
    let side = match parts.next()? {
        "b" => Aggressor::Buy,
        "s" => Aggressor::Sell,
        "u" => Aggressor::Unknown,
        _ => return None,
    };
    let trade_id = Some(parts.next()?).filter(|id| !id.is_empty());
    let deal_count = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(PluginTradeWire {
        timestamp_ms,
        price,
        quantity,
        side,
        trade_id: trade_id.map(str::to_string),
        deal_count: Some(deal_count),
    })
}

fn parse_gap(line: &str) -> Option<TapeGap> {
    let (from, to) = line.strip_prefix("G;")?.split_once(';')?;
    Some(TapeGap {
        from_ms: from.parse().ok()?,
        to_ms: to.parse().ok()?,
    })
}

/// Delete day folders beyond the newest [`KEEP_DAYS`]; folders not named by a date stay.
fn prune(root: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut days: Vec<(CivilDate, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| {
            let date = parse_yyyymmdd(entry.file_name().to_str()?)?;
            Some((date, entry.path()))
        })
        .collect();
    days.sort();
    let stale = days.len().saturating_sub(KEEP_DAYS);
    for (_, dir) in days.into_iter().take(stale) {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "tape_journal_tests.rs"]
mod tape_journal_tests;
