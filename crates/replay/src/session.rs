//! A loaded replay session: the trades of one instrument on one day.

use std::path::{Path, PathBuf};

use quantick_engine::Trade;
use quantick_engine::civil::{CivilDate, days_from_civil};

use crate::context::{self, ContextSeries};
use crate::format::{self, FileHeader, FormatError, ParseOptions, Quote, UtcOffset};

/// The calendar day a session file covers, taken from its file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SessionDate {
    pub year: i32,
    /// Month, 1–12.
    pub month: u32,
    /// Day of month, 1–31.
    pub day: u32,
}

impl SessionDate {
    /// Parse a `YYYYMMDD` or `YYYY-MM-DD` file stem.
    #[must_use]
    pub fn parse(stem: &str) -> Option<Self> {
        let digits: String = stem.chars().filter(char::is_ascii_digit).collect();
        if digits.len() != 8 || digits.len() != stem.chars().filter(|c| *c != '-').count() {
            return None;
        }
        let year: i32 = digits[0..4].parse().ok()?;
        let month: u32 = digits[4..6].parse().ok()?;
        let day: u32 = digits[6..8].parse().ok()?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// The ISO rendering, e.g. `2026-03-16`.
    #[must_use]
    pub fn label(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Days since 1970-01-01, read at UTC on purpose: only differences between
    /// two days are taken, so the broker's clock cancels out.
    #[must_use]
    pub fn epoch_day(self) -> i64 {
        days_from_civil(
            i64::from(self.year),
            i64::from(self.month),
            i64::from(self.day),
        )
    }
}

/// How far back a neighbouring tape may sit and still be the session before
/// this one. Holidays can put five calendar days between two B3 sessions; past
/// a week the nearest file is an old recording, and joining it would show a
/// months-long hole as order flow.
pub const MAX_DAY_BEFORE_GAP_DAYS: i64 = 7;

/// The session day joined in front of a recording, when one was.
#[derive(Debug, Clone)]
pub struct JoinedDay {
    pub path: PathBuf,
    /// Its session day, when the file name followed the convention.
    pub date: Option<SessionDate>,
    /// How many prints at the head of [`Session::trades`] are its.
    pub prints: usize,
    /// The holes that day's file names.
    pub gaps: Vec<(i64, i64)>,
}

/// Why the day before was not joined, when there was a file to join. Carried
/// rather than raised: a malformed neighbour must not cost the trader the day.
#[derive(Debug, Clone)]
pub struct DayBeforeProblem {
    /// What went wrong, naming the file it is about.
    pub detail: String,
    /// The one thing to do about it.
    pub advice: &'static str,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// The file could not be read from disk.
    #[error("cannot read {}: {message}", .path.display())]
    Read {
        path: PathBuf,
        /// The operating system's message.
        message: String,
    },
    /// The file was read but does not follow the replay format.
    #[error("{}: {error}", file_label(.path))]
    Format {
        /// The file that failed.
        path: PathBuf,
        /// Where and what.
        error: FormatError,
    },
}

impl SessionError {
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            SessionError::Read { path, .. } | SessionError::Format { path, .. } => path,
        }
    }

    #[must_use]
    pub fn advice(&self) -> &'static str {
        match self {
            SessionError::Read { .. } => {
                "Check the file still exists and that quantick may read it."
            }
            SessionError::Format { error, .. } => error.advice(),
        }
    }
}

/// The words for a day file's holes, `missing` of them; `None` for one that
/// was checked and is whole.
#[must_use]
pub fn holes_note(missing: Option<usize>) -> Option<String> {
    match missing {
        None => Some("holes not checked".to_owned()),
        Some(count) => (count > 0).then(|| holes(count)),
    }
}

/// `1 hole`, `2 holes`.
pub(crate) fn holes(count: usize) -> String {
    format!("{count} hole{}", if count == 1 { "" } else { "s" })
}

fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}

/// One instrument's trades for one session day, ready to play.
#[derive(Debug, Clone)]
pub struct Session {
    pub path: PathBuf,
    /// Instrument, from the `# symbol=` line or the parent folder.
    pub symbol: String,
    /// Session day, from the file name, when it followed the convention.
    pub date: Option<SessionDate>,
    pub header: FileHeader,
    /// Trades in chronological order — the replay's whole input.
    pub trades: Vec<Trade>,
    /// Quotes parallel to `trades`, when the caller asked to keep them.
    pub quotes: Vec<Quote>,
    /// Broker candles for the sessions before this one, from the sibling
    /// context file. `None` is an honest absence: the chart opens at the first print.
    pub context: Option<ContextSeries>,
    /// Why the sibling context file was not used, when one exists but could
    /// not be read. Never fails the load; carried so the interface can say so.
    pub context_problem: Option<FormatError>,
    /// The session day joined in front of this one, when one was asked for and
    /// found. Its prints lead `trades` (see `JoinedDay::prints`).
    pub day_before: Option<JoinedDay>,
    /// Why the day before is not there, when a file for it was found and could
    /// not be used.
    pub day_before_problem: Option<DayBeforeProblem>,
}

impl Session {
    /// Load and parse a session file.
    ///
    /// # Errors
    ///
    /// [`SessionError::Read`] when the file cannot be read, or
    /// [`SessionError::Format`] with the offending line when it does not follow
    /// the format.
    pub fn load(path: &Path, options: ParseOptions) -> Result<Self, SessionError> {
        let mut session = Self::load_tape(path, options)?;
        session.attach_context(&context::context_path(path));
        Ok(session)
    }

    /// The tape alone, with no sibling file read: all a joined day needs, since
    /// the chosen day's run-up candles already cover the week behind it.
    fn load_tape(path: &Path, options: ParseOptions) -> Result<Self, SessionError> {
        let text = std::fs::read_to_string(path).map_err(|e| SessionError::Read {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        Self::from_text(path, &crate::recording::clean_tape(text), options)
    }

    /// Load `path` with the session day before it joined in front of its
    /// prints, when one sits beside it in the folder. The session stays *about*
    /// `path` (its day, header, run-up) and says what was joined in
    /// [`day_before`](Self::day_before).
    ///
    /// A neighbour that is absent, too far back, cut off, malformed or out of order is
    /// not an error: the requested day loads either way, and the reason goes to
    /// [`day_before_problem`](Self::day_before_problem).
    ///
    /// # Errors
    ///
    /// The same as [`load`](Self::load), and only ever about `path` itself.
    pub fn load_with_day_before(path: &Path, options: ParseOptions) -> Result<Self, SessionError> {
        let mut session = Self::load(path, options)?;
        let Some(earlier) = day_before_path(path) else {
            return Ok(session);
        };
        if let Some(problem) = session.weekdays_missing(path, &earlier) {
            session.day_before_problem = Some(problem);
            return Ok(session);
        }
        match Self::load_tape(&earlier, options) {
            Ok(before) => session.join_day_before(&earlier, before),
            Err(error) => {
                session.day_before_problem = Some(DayBeforeProblem {
                    detail: error.to_string(),
                    advice: error.advice(),
                });
            }
        }
        Ok(session)
    }

    /// Why `earlier` must not go in front of an all-day tape: with a weekday
    /// missing between them, the join would draw the hole as one price jump.
    fn weekdays_missing(&self, path: &Path, earlier: &Path) -> Option<DayBeforeProblem> {
        const ALL_DAY_MS: i64 = 23 * 60 * 60 * 1_000;
        if self.trades.last()?.timestamp_ms - self.start_ms() <= ALL_DAY_MS {
            return None;
        }
        let from = date_from_path(earlier)?.epoch_day();
        let mut between = from + 1..date_from_path(path)?.epoch_day();
        let weekday = |day| CivilDate::from_day_number(day).weekday() < 5;
        between.any(weekday).then(|| DayBeforeProblem {
            detail: format!(
                "{} is not joined: weekdays are missing after it",
                file_label(earlier)
            ),
            advice: "Download the missing days, if the market traded on them.",
        })
    }

    /// Put `before`'s prints in front of this session's own.
    ///
    /// The joined stream is numbered once through, so a consumer keyed by
    /// print id never sees the same id twice across the two tapes. Refused,
    /// with a reason, when the neighbour holds nothing or ends after this
    /// session opens: prints must never step backwards.
    fn join_day_before(&mut self, path: &Path, before: Self) {
        // Checked here as well as when the file was picked: the metadata
        // symbol outranks the file name, so a file named for this contract can
        // still hold another's prints.
        if before.symbol != self.symbol {
            self.day_before_problem = Some(DayBeforeProblem {
                detail: format!(
                    "{} holds {} prints, not {}",
                    file_label(path),
                    before.symbol,
                    self.symbol
                ),
                advice: "Keep one folder per instrument, or name the files for the contract they hold.",
            });
            return;
        }
        let Some(last) = before.trades.last() else {
            self.day_before_problem = Some(DayBeforeProblem {
                detail: format!("{} holds no prints", file_label(path)),
                advice: "Download that day again; an empty tape has nothing to replay.",
            });
            return;
        };
        if last.timestamp_ms > self.start_ms() {
            self.day_before_problem = Some(DayBeforeProblem {
                detail: format!("{} ends after this session opens", file_label(path)),
                advice: "Check both files are the days their names claim, and that both were exported against the same broker clock.",
            });
            return;
        }
        let joined = before.trades.len();
        let gaps = before.header.gaps.unwrap_or_default();
        // Quotes are parallel to trades or nothing: kept only when both days
        // carry one for every print they hold.
        let quotes_align = before.quotes.len() == joined && self.quotes.len() == self.trades.len();
        let date = before.date;

        let mut trades = before.trades;
        trades.append(&mut self.trades);
        for (index, trade) in trades.iter_mut().enumerate() {
            trade.agg_id = index as u64 + 1;
        }
        self.trades = trades;

        let mut own_quotes = std::mem::take(&mut self.quotes);
        self.quotes = if quotes_align {
            let mut quotes = before.quotes;
            quotes.append(&mut own_quotes);
            quotes
        } else {
            Vec::new()
        };

        self.day_before = Some(JoinedDay {
            path: path.to_path_buf(),
            date,
            prints: joined,
            gaps,
        });
    }

    /// Read the sibling context file into this session, if it is there.
    /// Absent is fine; present-but-unreadable goes to
    /// [`context_problem`](Self::context_problem) rather than failing the load.
    fn attach_context(&mut self, path: &Path) {
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        match context::parse_context(&text) {
            Ok(series) => self.context = Some(series),
            Err(error) => self.context_problem = Some(error),
        }
    }

    /// Parse an already-read session file (the load path without a disk).
    ///
    /// # Errors
    ///
    /// [`SessionError::Format`] with the offending line.
    pub fn from_text(path: &Path, text: &str, options: ParseOptions) -> Result<Self, SessionError> {
        let parsed = format::parse_file(text, options).map_err(|error| SessionError::Format {
            path: path.to_path_buf(),
            error,
        })?;
        let symbol = parsed
            .header
            .symbol
            .clone()
            .or_else(|| symbol_from_path(path))
            .unwrap_or_else(|| "unknown".to_string());
        Ok(Self {
            path: path.to_path_buf(),
            symbol,
            date: date_from_path(path),
            header: parsed.header,
            trades: parsed.trades,
            quotes: parsed.quotes,
            context: None,
            context_problem: None,
            day_before: None,
            day_before_problem: None,
        })
    }

    /// Every hole named by the day played and the one joined in front of it,
    /// oldest first.
    #[must_use]
    pub fn gaps(&self) -> Vec<(i64, i64)> {
        let before = self.day_before.iter().flat_map(|day| &day.gaps);
        let own = self.header.gaps.iter().flatten();
        before.chain(own).copied().collect()
    }

    /// Instrument and day, e.g. `WINJ26 · 2026-03-16`.
    #[must_use]
    pub fn label(&self) -> String {
        match self.date {
            Some(date) => format!("{} · {}", self.symbol, date.label()),
            None => format!("{} · {}", self.symbol, file_label(&self.path)),
        }
    }

    /// Timestamp of the first trade, in epoch milliseconds, of the joined day
    /// when there is one: where anything drawn in front of the prints must stop.
    #[must_use]
    pub fn start_ms(&self) -> i64 {
        self.trades.first().map_or(0, |t| t.timestamp_ms)
    }

    /// How many prints at the head of `trades` came from the joined day; zero
    /// when none was.
    #[must_use]
    pub fn day_before_prints(&self) -> usize {
        self.day_before.as_ref().map_or(0, |joined| joined.prints)
    }

    /// Timestamp of the first print of the session's *own* day: where playback
    /// opens and a restart returns to.
    #[must_use]
    pub fn day_start_ms(&self) -> i64 {
        self.trades
            .get(self.day_before_prints())
            .or_else(|| self.trades.last())
            .map_or(0, |t| t.timestamp_ms)
    }

    /// The joined day as a person reads it (`2026-03-13`, or the file name
    /// when it does not follow the convention). `None` when nothing was joined.
    #[must_use]
    pub fn day_before_label(&self) -> Option<String> {
        let joined = self.day_before.as_ref()?;
        Some(
            joined
                .date
                .map_or_else(|| file_label(&joined.path), SessionDate::label),
        )
    }

    /// Timestamp of the last trade, in epoch milliseconds.
    #[must_use]
    pub fn end_ms(&self) -> i64 {
        self.trades.last().map_or(0, |t| t.timestamp_ms)
    }

    /// How much market time the session covers, in milliseconds.
    #[must_use]
    pub fn span_ms(&self) -> i64 {
        self.end_ms().saturating_sub(self.start_ms())
    }

    #[must_use]
    pub fn timezone(&self) -> UtcOffset {
        self.header.timezone
    }
}

/// The instrument a path implies: the `SYMBOL` in `SYMBOL/20260316.csv`, or the
/// `SYMBOL` in `SYMBOL-20260316.csv`.
#[must_use]
pub fn symbol_from_path(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy();
    if let Some((symbol, tail)) = stem.rsplit_once(['-', '_'])
        && SessionDate::parse(tail).is_some()
        && !symbol.is_empty()
    {
        return Some(symbol.to_string());
    }
    let parent = path.parent()?.file_name()?.to_string_lossy().to_string();
    (!parent.is_empty()).then_some(parent)
}

/// The tape of the session day before `path`, when one sits beside it.
///
/// The newest file in the same folder for the same instrument (the flat layout
/// puts every contract in one folder) whose day is strictly earlier: the
/// folder's contents are the calendar, so a Monday reaches Friday.
///
/// `None` when `path` has no day in its name, nothing earlier is there, the
/// nearest is further back than [`MAX_DAY_BEFORE_GAP_DAYS`], or the folder
/// cannot be listed.
#[must_use]
pub fn day_before_path(path: &Path) -> Option<PathBuf> {
    let day = date_from_path(path)?;
    let symbol = symbol_from_path(path);
    let folder = path.parent()?;
    let mut best: Option<(SessionDate, PathBuf)> = None;
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let candidate = entry.path();
        if !candidate
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
        {
            continue;
        }
        // A `.context.csv` carries no day in its stem, so it falls out here.
        let Some(date) = date_from_path(&candidate) else {
            continue;
        };
        // Strictly earlier, which also drops `path` itself and any second
        // spelling of the same day.
        if date >= day {
            continue;
        }
        if symbol_from_path(&candidate) != symbol {
            continue;
        }
        // Newer wins; a tie is broken by path so `read_dir` order never
        // reaches the output.
        let better = match best.as_ref() {
            None => true,
            Some((newest, path)) => date > *newest || (date == *newest && candidate < *path),
        };
        if better {
            best = Some((date, candidate));
        }
    }
    let (date, tape) = best?;
    (day.epoch_day().saturating_sub(date.epoch_day()) <= MAX_DAY_BEFORE_GAP_DAYS).then_some(tape)
}

/// The session day a file name implies, from `20260316.csv` or
/// `SYMBOL-20260316.csv`.
#[must_use]
pub fn date_from_path(path: &Path) -> Option<SessionDate> {
    let stem = path.file_stem()?.to_string_lossy();
    SessionDate::parse(&stem).or_else(|| {
        let (_, tail) = stem.rsplit_once(['-', '_'])?;
        SessionDate::parse(tail)
    })
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod session_tests;
