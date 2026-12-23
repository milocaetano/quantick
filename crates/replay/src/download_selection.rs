//! Which days the Get data calendar picked, and what downloading them means.
//!
//! A click toggles an offered day, a Shift+click adds every offered day from
//! the last one clicked, and a several-day download is a queue: oldest first,
//! one single-day request at a time, skipping days the folder already holds.
//! [`DownloadDays`] is the tab's whole state; each row's request is built from
//! a [`DayTemplate`] frozen when Download was clicked, so a mid-queue edit never
//! reaches a later day. Days are `YYYY-MM-DD` strings, so a `BTreeSet<String>`
//! iterates oldest first, which is the fetch order.
//!
//! A day whose tape is on disk is never fetched again: the exporter moves a
//! file into place only once whole, so a tape there is never truncated, and
//! re-exporting would overwrite a recording the trader may have corrected. A
//! missing run-up beside a skipped day is said on its row, read from the
//! folder on every scan.

use std::collections::BTreeSet;
use std::ops::Bound;
use std::path::PathBuf;

use crate::Library;
use crate::deals::grouped;
pub use crate::format::days_in_month;
use crate::format::{CivilTime, UtcOffset};

/// Roughly how many bytes one tick costs in the replay format, measured on a
/// real B3 export (19,139,000 bytes for 389,622 prints). Sizes the estimate
/// only, labelled as approximate.
pub const BYTES_PER_TICK: u64 = 49;

/// Rough prints per session for the estimate, when nothing better is known:
/// an order-of-magnitude figure, and the interface says "about".
pub const TYPICAL_TICKS_PER_SESSION: u64 = 1_000_000;

/// The days picked on the calendar. The anchor is the last day clicked, picked
/// or not: a Shift+click ranges from there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DaySelection {
    days: BTreeSet<String>,
    anchor: Option<String>,
}

impl DaySelection {
    /// A click on `day`; `extend` is Shift held.
    ///
    /// A plain click toggles the day. A Shift+click adds every day `offered`
    /// holds between the anchor and `day`, both included, and never takes one
    /// out; un-picking a day leaves no anchor behind. A day not in `offered` is
    /// never picked.
    pub fn click(&mut self, day: &str, offered: &BTreeSet<String>, extend: bool) {
        if !offered.contains(day) {
            return;
        }
        match self.anchor.as_deref().filter(|_| extend) {
            Some(anchor) => {
                let (from, to) = if anchor <= day {
                    (anchor, day)
                } else {
                    (day, anchor)
                };
                self.days.extend(
                    offered
                        .range::<str, _>((Bound::Included(from), Bound::Included(to)))
                        .cloned(),
                );
            }
            None => {
                if self.days.remove(day) {
                    // A range from a day just taken out would put it back.
                    self.anchor = None;
                    return;
                }
                self.days.insert(day.to_owned());
            }
        }
        self.anchor = Some(day.to_owned());
    }

    /// Forget every pick and the anchor: another contract's days are not this
    /// one's.
    pub fn clear(&mut self) {
        self.days.clear();
        self.anchor = None;
    }

    #[must_use]
    pub fn contains(&self, day: &str) -> bool {
        self.days.contains(day)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.days.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.days.is_empty()
    }

    /// The day picked, when exactly one is: the single-day download, with
    /// the day before it and the tape opened at the end, is for that case.
    #[must_use]
    pub fn only(&self) -> Option<&str> {
        if self.days.len() == 1 {
            self.days.first().map(String::as_str)
        } else {
            None
        }
    }

    /// The picked days, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.days.iter().map(String::as_str)
    }
}

/// The days of `symbol` whose tape the scanned folder holds, `YYYY-MM-DD`; the
/// symbol is matched exactly.
#[must_use]
pub fn held_days(library: &Library, symbol: &str) -> BTreeSet<String> {
    days_of(library, symbol, false)
}

fn days_of(library: &Library, symbol: &str, whole: bool) -> BTreeSet<String> {
    library
        .sessions
        .iter()
        .filter(|held| held.symbol == symbol && (held.has_context || !whole))
        .filter_map(|held| held.date.map(|d| d.label()))
        .collect()
}

/// The days on disk for the typed symbol, read once per folder scan and
/// symbol rather than once per frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldDays {
    /// The symbol these were read for; `None` until read, and after a rescan.
    symbol: Option<String>,
    /// Days whose tape and run-up are both in the folder.
    whole: BTreeSet<String>,
    /// Days whose tape is in the folder, run-up or not.
    tapes: BTreeSet<String>,
}

impl HeldDays {
    /// The folder was scanned again: read it afresh on the next refresh.
    pub fn rescanned(&mut self) {
        self.symbol = None;
    }

    /// Read `library` for `symbol`, unless that is what is already held.
    pub fn refresh(&mut self, library: Option<&Library>, symbol: &str) {
        if self.symbol.as_deref() == Some(symbol) {
            return;
        }
        let read = |whole| library.map_or_else(BTreeSet::new, |l| days_of(l, symbol, whole));
        self.whole = read(true);
        self.tapes = read(false);
        self.symbol = Some(symbol.to_owned());
    }

    /// Whether the folder holds `day`'s tape, run-up or not: such a day is
    /// already here, and is never downloaded over.
    #[must_use]
    pub fn contains(&self, day: &str) -> bool {
        self.tapes.contains(day)
    }

    /// Whether `day`'s run-up file sits beside its tape — said beside a
    /// skipped day, never a reason to fetch it again.
    #[must_use]
    pub fn has_run_up(&self, day: &str) -> bool {
        self.whole.contains(day)
    }
}

/// What every day of one several-day download shares, frozen when Download
/// was clicked: the symbol, the run-up, the stated clock and the folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DayTemplate {
    pub symbol: String,
    /// Sessions of run-up candles in front of each day.
    pub context_sessions: u32,
    /// The broker clock the trader stated, if they had to.
    pub utc_offset_s: Option<i32>,
    /// The folder every tape goes into.
    pub out_dir: PathBuf,
}

/// Where one day of a several-day download stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DayStatus {
    Waiting,
    Running {
        /// Prints written so far.
        ticks: u64,
        /// Sessions of run-up written so far.
        run_up: u32,
    },
    Fetched {
        /// Prints it holds.
        ticks: u64,
        /// Sessions of run-up the broker served, which may be fewer than
        /// asked for — or none.
        run_up: u32,
    },
    /// Already in the folder, so skipped.
    AlreadyHere {
        /// Whether its run-up file sits beside it.
        run_up: bool,
    },
    /// The provider refused it.
    Refused {
        /// What the provider said.
        headline: String,
        /// What to do about it, when the provider said.
        fix: Option<String>,
    },
    /// Never asked for: an earlier day was refused for a reason every day
    /// would be refused for.
    NotTried,
    /// The trader cancelled before it landed.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchRow {
    pub day: String,
    pub status: DayStatus,
}

impl BatchRow {
    /// The row as the panel prints it, with a refusal's fix on its own line;
    /// `asked` is the run-up every day was asked for.
    #[must_use]
    pub fn line(&self, asked: u32) -> String {
        let day = &self.day;
        match &self.status {
            DayStatus::Waiting => format!("{day} — waiting"),
            DayStatus::Running { ticks, .. } => {
                format!("{day} — downloading, {} prints so far", prints(*ticks))
            }
            DayStatus::Fetched { ticks, run_up } if *run_up < asked => format!(
                "{day} — {} prints downloaded, run-up short: {run_up} of {asked} sessions — \
                 the broker held fewer sessions than asked for",
                prints(*ticks)
            ),
            DayStatus::Fetched { ticks, .. } => {
                format!("{day} — {} prints downloaded", prints(*ticks))
            }
            DayStatus::AlreadyHere { run_up: true } => format!("{day} — already here, skipped"),
            DayStatus::AlreadyHere { run_up: false } => {
                format!("{day} — already here, skipped (no run-up beside it)")
            }
            DayStatus::Refused { headline, fix } => match fix {
                Some(fix) => format!("{day} — refused: {headline}\n{fix}"),
                None => format!("{day} — refused: {headline}"),
            },
            DayStatus::NotTried => {
                format!("{day} — not tried: every day would be refused the same way")
            }
            DayStatus::Cancelled => format!("{day} — cancelled"),
        }
    }
}

/// How a several-day download ended, or stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BatchSummary {
    /// Days that landed.
    pub fetched: usize,
    /// Of those, days whose run-up came short of what was asked for.
    pub short_run_up: usize,
    /// Days skipped because the folder held them.
    pub already_here: usize,
    /// Of those, days with no run-up file beside the tape.
    pub without_run_up: usize,
    /// Days the provider refused.
    pub refused: usize,
    /// Days never asked for after a refusal every day would repeat.
    pub not_tried: usize,
    /// Days the trader cancelled.
    pub cancelled: usize,
    /// Prints across every day that landed.
    pub ticks: u64,
}

impl BatchSummary {
    /// The summary as the panel prints it. Nothing is opened on the chart
    /// after several days, so it says where they went.
    #[must_use]
    pub fn line(&self) -> String {
        let short = match self.short_run_up {
            0 => String::new(),
            n => format!(", {n} with a short run-up"),
        };
        let bare = match self.without_run_up {
            0 => String::new(),
            n => format!(" ({n} without run-up)"),
        };
        let mut line = format!(
            "{} fetched ({} prints{short}) · {} already here{bare} · {} refused",
            self.fetched,
            prints(self.ticks),
            self.already_here,
            self.refused
        );
        if self.not_tried > 0 {
            line.push_str(&format!(" · {} not tried", self.not_tried));
        }
        if self.cancelled > 0 {
            line.push_str(&format!(" · {} cancelled", self.cancelled));
        }
        line.push_str(" — they are listed under My sessions");
        line
    }
}

/// A several-day download: one row per picked day, oldest first, and the
/// request every one of them is asked with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DayBatch {
    rows: Vec<BatchRow>,
    template: DayTemplate,
}

impl DayBatch {
    /// The queue for `selection`, oldest first, with held days skipped:
    /// `held` answers `Some(run-up beside it?)` for a day whose tape is on
    /// disk, `None` for one to fetch.
    #[must_use]
    pub fn plan(
        selection: &DaySelection,
        held: impl Fn(&str) -> Option<bool>,
        template: DayTemplate,
    ) -> Self {
        let rows = selection
            .iter()
            .map(|day| BatchRow {
                day: day.to_owned(),
                status: held(day).map_or(DayStatus::Waiting, |run_up| DayStatus::AlreadyHere {
                    run_up,
                }),
            })
            .collect();
        Self { rows, template }
    }

    #[must_use]
    pub fn rows(&self) -> &[BatchRow] {
        &self.rows
    }

    #[must_use]
    pub fn template(&self) -> &DayTemplate {
        &self.template
    }

    /// How many days still have to be downloaded.
    #[must_use]
    pub fn to_fetch(&self) -> usize {
        self.count(|status| matches!(status, DayStatus::Waiting))
    }

    /// Start the oldest waiting day and name it, unless one is already
    /// running: the provider is asked for one day at a time.
    pub fn begin_next(&mut self) -> Option<String> {
        if self.running().is_some() {
            return None;
        }
        let row = self
            .rows
            .iter_mut()
            .find(|row| row.status == DayStatus::Waiting)?;
        row.status = DayStatus::Running {
            ticks: 0,
            run_up: 0,
        };
        Some(row.day.clone())
    }

    #[must_use]
    pub fn running(&self) -> Option<&str> {
        self.rows
            .iter()
            .find(|row| matches!(row.status, DayStatus::Running { .. }))
            .map(|row| row.day.as_str())
    }

    /// Prints written so far for the running day.
    pub fn progress(&mut self, ticks: u64) {
        self.settle(|_, run_up| DayStatus::Running { ticks, run_up });
    }

    /// The running day's run-up landed, `sessions` of it.
    pub fn run_up(&mut self, sessions: u32) {
        self.settle(|ticks, _| DayStatus::Running {
            ticks,
            run_up: sessions,
        });
    }

    /// The running day landed, with whatever run-up it said it wrote.
    pub fn finish(&mut self) {
        self.settle(|ticks, run_up| DayStatus::Fetched { ticks, run_up });
    }

    /// The running day was refused. When `every_day` (no interpreter, no
    /// terminal, unknown clock, unserved instrument), the waiting days are not asked for.
    pub fn refuse(&mut self, headline: String, fix: Option<String>, every_day: bool) {
        self.settle(|_, _| DayStatus::Refused { headline, fix });
        if every_day {
            self.replace_waiting(&DayStatus::NotTried);
        }
    }

    /// Stop: the running day and every waiting one are cancelled.
    pub fn cancel(&mut self) {
        self.settle(|_, _| DayStatus::Cancelled);
        self.replace_waiting(&DayStatus::Cancelled);
    }

    /// Whether nothing is running or waiting.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.running().is_none() && self.to_fetch() == 0
    }

    #[must_use]
    pub fn summary(&self) -> BatchSummary {
        let mut summary = BatchSummary::default();
        for row in &self.rows {
            match row.status {
                DayStatus::Fetched { ticks, run_up } => {
                    summary.fetched += 1;
                    summary.short_run_up += usize::from(run_up < self.template.context_sessions);
                    summary.ticks += ticks;
                }
                DayStatus::AlreadyHere { run_up } => {
                    summary.already_here += 1;
                    summary.without_run_up += usize::from(!run_up);
                }
                DayStatus::Refused { .. } => summary.refused += 1,
                DayStatus::NotTried => summary.not_tried += 1,
                DayStatus::Cancelled => summary.cancelled += 1,
                DayStatus::Waiting | DayStatus::Running { .. } => {}
            }
        }
        summary
    }

    fn count(&self, matches: impl Fn(&DayStatus) -> bool) -> usize {
        self.rows.iter().filter(|row| matches(&row.status)).count()
    }

    fn replace_waiting(&mut self, with: &DayStatus) {
        for row in &mut self.rows {
            if row.status == DayStatus::Waiting {
                row.status = with.clone();
            }
        }
    }

    /// Move the running row on, handing the new status its prints and
    /// run-up so far.
    fn settle(&mut self, next: impl FnOnce(u64, u32) -> DayStatus) {
        if let Some(row) = self
            .rows
            .iter_mut()
            .find(|row| matches!(row.status, DayStatus::Running { .. }))
            && let DayStatus::Running { ticks, run_up } = row.status
        {
            row.status = next(ticks, run_up);
        }
    }
}

/// The day the provider holds immediately before `day`, when it holds one. The
/// broker's own list is the calendar, so weekends and holidays need no table.
/// `None` on the oldest day held.
#[must_use]
pub fn day_before<'a>(offered: &'a BTreeSet<String>, day: &str) -> Option<&'a str> {
    // Bounds rather than `..day`: a `RangeTo<&str>` cannot address a set of
    // `String` without an allocation, and this is read every frame.
    offered
        .range::<str, _>((Bound::Unbounded, Bound::Excluded(day)))
        .next_back()
        .map(String::as_str)
}

/// The day a single-day download would fetch behind the chosen one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayBeforeTarget {
    pub day: String,
    /// Whether the replay folder already holds it: it still joins the chosen
    /// day on the chart, but nothing is downloaded for it.
    pub on_disk: bool,
}

impl DayBeforeTarget {
    /// The day to *download*: this one, unless the folder already holds it.
    #[must_use]
    pub fn to_fetch(&self) -> Option<String> {
        (!self.on_disk).then(|| self.day.clone())
    }
}

/// The Get data tab's days: what is picked, what the folder holds, and the
/// several-day download running over them, kept agreeing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadDays {
    pub selection: DaySelection,
    pub held: HeldDays,
    batch: Option<DayBatch>,
}

impl DownloadDays {
    #[must_use]
    pub fn batch(&self) -> Option<&DayBatch> {
        self.batch.as_ref()
    }

    /// Forget the last several-day download, as any new request does.
    pub fn forget_batch(&mut self) {
        self.batch = None;
    }

    #[must_use]
    pub fn running(&self) -> Option<&str> {
        self.batch.as_ref()?.running()
    }

    /// Plan a several-day download of the picks, held days skipped.
    pub fn begin(&mut self, template: DayTemplate) {
        let held = &self.held;
        self.batch = Some(DayBatch::plan(
            &self.selection,
            |d| held.contains(d).then(|| held.has_run_up(d)),
            template,
        ));
    }

    /// Start the next waiting day: its date and the frozen request to ask it with.
    pub fn begin_next(&mut self) -> Option<(String, DayTemplate)> {
        let batch = self.batch.as_mut()?;
        let day = batch.begin_next()?;
        Some((day, batch.template.clone()))
    }

    pub fn progress(&mut self, ticks: u64) {
        self.batch_mut(|batch| batch.progress(ticks));
    }

    pub fn run_up(&mut self, sessions: u32) {
        self.batch_mut(|batch| batch.run_up(sessions));
    }

    pub fn finish(&mut self) {
        self.batch_mut(DayBatch::finish);
    }

    /// The running day was refused; see [`DayBatch::refuse`].
    pub fn refuse(&mut self, headline: String, fix: Option<String>, every_day: bool) {
        self.batch_mut(|batch| batch.refuse(headline, fix, every_day));
    }

    pub fn cancel(&mut self) {
        self.batch_mut(DayBatch::cancel);
    }

    /// Whether several days are picked and every one is already here.
    #[must_use]
    pub fn nothing_to_fetch(&self) -> bool {
        self.selection.len() > 1 && self.selection.iter().all(|d| self.held.contains(d))
    }

    /// The sentence above the Download button for several picks: every picked
    /// day counted, sized by the ones that will actually be fetched.
    #[must_use]
    pub fn estimate(&self, context_sessions: u32) -> String {
        let picked = self.selection.len();
        let held = self
            .selection
            .iter()
            .filter(|d| self.held.contains(d))
            .count();
        let fetch = picked - held;
        if fetch == 0 {
            return format!("{picked} days, all already here — nothing to download");
        }
        format!(
            "{fetch} of {picked} days to fetch ({held} already here) · about {} · \
             run-up {context_sessions} session(s) each · nothing opens on the chart",
            size_label(tape_bytes(fetch as u64))
        )
    }

    /// The day a single-day download would fetch behind the one picked:
    /// `None` when the tick is off, unless exactly one day is picked, before
    /// the look-up has answered, or when the broker holds nothing earlier.
    #[must_use]
    pub fn day_before_target(
        &self,
        ticked: bool,
        offered: Option<&BTreeSet<String>>,
    ) -> Option<DayBeforeTarget> {
        if !ticked {
            return None;
        }
        let earlier = day_before(offered?, self.selection.only()?)?;
        Some(DayBeforeTarget {
            day: earlier.to_owned(),
            on_disk: self.held.contains(earlier),
        })
    }

    /// The sentence under the *day before* tick: which day the download would
    /// reach for, or why none. The tick decides which sentence is true, never
    /// the picked day; before the look-up answers nothing is claimed about what
    /// the broker holds.
    #[must_use]
    pub fn day_before_note(
        &self,
        ticked: bool,
        looked_up: bool,
        target: Option<&DayBeforeTarget>,
    ) -> String {
        if self.selection.len() > 1 {
            return "Off while several days are picked: each downloads on its own, and none \
                    opens on the chart."
                .to_string();
        }
        if !ticked {
            return "Only the day you pick is downloaded; the run-up above stays broker candles."
                .to_string();
        }
        if !looked_up {
            return "The session before the day you pick comes with it, once the terminal has \
                    said which days it holds."
                .to_string();
        }
        if self.selection.is_empty() {
            return "The session before the day you pick comes with it.".to_string();
        }
        match target {
            Some(target) if target.on_disk => format!(
                "{} is already in this folder, and replays in front of the day you pick.",
                target.day
            ),
            Some(target) => format!(
                "{} comes too, so the open you rehearse has real order flow behind it.",
                target.day
            ),
            None => "The broker holds no earlier day for this contract.".to_string(),
        }
    }

    fn batch_mut(&mut self, change: impl FnOnce(&mut DayBatch)) {
        if let Some(batch) = self.batch.as_mut() {
            change(batch);
        }
    }
}

/// About how many bytes `tapes` days of prints take on disk.
#[must_use]
pub fn tape_bytes(tapes: u64) -> u64 {
    tapes * TYPICAL_TICKS_PER_SESSION * BYTES_PER_TICK
}

/// A count of prints as the Get data tab has always shown it: `1,234,567`.
#[must_use]
pub fn prints(ticks: u64) -> String {
    grouped(ticks, ',')
}

/// `2026-08-12` → `(2026, 8, 12)`.
#[must_use]
pub fn parse_day(iso: &str) -> Option<(i64, u32, u32)> {
    let mut parts = iso.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Some((year, month, day))
}

#[must_use]
pub fn previous_month(year: i64, month: u32) -> (i64, u32) {
    if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

#[must_use]
pub fn next_month(year: i64, month: u32) -> (i64, u32) {
    if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

/// `8` → `August`.
#[must_use]
pub fn month_name(month: u32) -> &'static str {
    const NAMES: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    NAMES.get((month as usize).wrapping_sub(1)).unwrap_or(&"—")
}

/// Which column a date falls in, with Monday at 0, from this crate's own
/// civil-date arithmetic.
#[must_use]
pub fn weekday_monday_first(year: i64, month: u32, day: u32) -> usize {
    let ms = CivilTime {
        year,
        month,
        day,
        hour: 0,
        minute: 0,
        second: 0,
        milli: 0,
    }
    .epoch_millis(UtcOffset::UTC);
    let days = ms.div_euclid(86_400_000);
    // 1970-01-01 was a Thursday, which is column 3 when Monday is 0.
    usize::try_from((days + 3).rem_euclid(7)).unwrap_or(0)
}

#[must_use]
pub fn size_label(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let size = bytes as f64;
    if size >= KB * KB {
        format!("{:.1} MB", size / (KB * KB))
    } else if size >= KB {
        format!("{:.0} kB", size / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
#[path = "download_selection_tests.rs"]
mod download_selection_tests;
