//! Calendar statistics, selection and date labels shared by report surfaces.
use quantick_engine::civil::{CivilDate, DateRange, TzOffset, parse_iso_date};
use quantick_trading::ClosedTrade;
use rust_decimal::Decimal;
use std::collections::{BTreeMap, BTreeSet};
/// `January`…`December`, for the calendar's own header.
pub fn month_name(month: i64) -> &'static str {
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
    usize::try_from(month - 1)
        .ok()
        .and_then(|index| NAMES.get(index))
        .copied()
        .unwrap_or("???")
}

/// What one civil day holds — the calendar cell's whole story.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DayStat {
    pub trades: usize,
    pub wins: usize,
    pub net: Decimal,
}

/// What a day cell says under its number, and how a picked day is filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayFace {
    /// The ledger's Dates picker: the day's trade count, picked days tinted.
    Trades,
    /// The report's popover: the day's compact net, picked days filled solid.
    Net,
}

impl DayFace {
    /// The figure printed under the day number.
    pub fn figure(self, stat: &DayStat) -> String {
        match self {
            Self::Trades => stat.trades.to_string(),
            Self::Net => crate::format::fmt_compact_signed_points(stat.net),
        }
    }

    /// Whether a picked day is filled solid rather than tinted.
    pub fn fills_pick(self) -> bool {
        self == Self::Net
    }
}

/// Which civil days hold trades, and what each one did. Built once per history load
/// and per timezone, never per frame, so a 60 fps repaint never walks months of history.
#[derive(Debug, Clone, Default)]
pub struct DayIndex {
    days: BTreeMap<i64, DayStat>,
}

impl DayIndex {
    /// Index every trade by the civil day it *closed* on, as the ledger, equity curve and
    /// period filter do; `tz` is the caller's cache key (`report_days_key`), not kept.
    pub fn build<'a>(trades: impl Iterator<Item = &'a ClosedTrade>, tz: TzOffset) -> Self {
        let mut days: BTreeMap<i64, DayStat> = BTreeMap::new();
        for trade in trades {
            let day = CivilDate::from_ms(trade.closed_ms, tz).day_number();
            let stat = days.entry(day).or_default();
            stat.trades += 1;
            if trade.net_points() > Decimal::ZERO {
                stat.wins += 1;
            }
            stat.net = stat.net.saturating_add(trade.net_points());
        }
        Self { days }
    }

    /// What that day holds, or `None` when it holds nothing.
    pub fn stat(&self, date: CivilDate) -> Option<DayStat> {
        self.days.get(&date.day_number()).copied()
    }

    /// Oldest day holding a trade.
    pub fn first(&self) -> Option<CivilDate> {
        self.days
            .keys()
            .next()
            .map(|day| CivilDate::from_day_number(*day))
    }

    /// Newest day holding a trade — where the calendar opens.
    pub fn last(&self) -> Option<CivilDate> {
        self.days
            .keys()
            .next_back()
            .map(|day| CivilDate::from_day_number(*day))
    }

    pub fn span_label(&self) -> String {
        match (self.first(), self.last()) {
            (Some(first), Some(last)) => format!(
                "{} day(s) with trades · {} to {}",
                self.len(),
                first.iso(),
                last.iso()
            ),
            _ => "no days on record in this scope".to_owned(),
        }
    }

    pub fn len(&self) -> usize {
        self.days.len()
    }

    pub fn is_empty(&self) -> bool {
        self.days.is_empty()
    }
}

/// The ledger calendar's click state machine. A first click picks a day and filters
/// to it immediately; a second click turns the pick into a span; clicking the picked
/// day again clears.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DaySelection {
    /// Nothing picked — the anchor-relative period pills are in charge.
    #[default]
    None,
    /// One day picked, and filtering to it; a second click extends.
    Anchor(CivilDate),
    Range(DateRange),
}

impl DaySelection {
    pub fn click(self, day: CivilDate) -> Self {
        match self {
            Self::Anchor(anchor) if anchor == day => Self::None,
            Self::Anchor(anchor) => Self::Range(DateRange::new(anchor, day)),
            // A closed span restarts rather than growing, or the
            // two ends would be impossible to tell apart.
            Self::None | Self::Range(_) => Self::Anchor(day),
        }
    }

    /// The span this selection filters on; `None` means "not filtering".
    pub fn range(self) -> Option<DateRange> {
        match self {
            Self::None => None,
            Self::Anchor(day) => Some(DateRange {
                start: day,
                end: day,
            }),
            Self::Range(range) => Some(range),
        }
    }

    pub fn contains(self, day: CivilDate) -> bool {
        self.range()
            .is_some_and(|range| day >= range.start && day <= range.end)
    }
}

/// The ledger calendar's widget state between frames: which month is on
/// screen, what is picked, and whether the panel is expanded at all.
#[derive(Debug, Clone, Copy, Default)]
pub struct CalendarState {
    pub open: bool,
    /// First day of the month on screen; `None` until the first draw picks
    /// the newest day that holds a trade.
    pub month: Option<CivilDate>,
    pub selection: DaySelection,
}

/// How many runs a label names before it says "…": a chip has one line.
const LABEL_RUNS: usize = 3;

/// Most days one call may name, about a quarter; a longer window is what
/// the period pills are for, and the readback stays bounded.
pub const MAX_LISTED_DAYS: usize = 92;

/// The report's date filter: any set of civil days in the display timezone,
/// contiguous or not. Empty means "not filtering" — the period pills are in
/// charge. A trade belongs when the civil day it *closed* on is in the set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct DaySet {
    days: BTreeSet<i64>,
}

impl DaySet {
    /// Every day from `a` through `b`, in either order.
    #[must_use]
    pub fn span(a: CivilDate, b: CivilDate) -> Self {
        let mut set = Self::default();
        set.add_span(a, b);
        set
    }

    #[must_use]
    pub fn single(day: CivilDate) -> Self {
        Self::span(day, day)
    }

    /// Picked days in order. A click is a toggle: picking a picked day again takes it out.
    pub fn toggle(&mut self, day: CivilDate) {
        if !self.days.remove(&day.day_number()) {
            self.days.insert(day.day_number());
        }
    }

    /// Add every day from `a` through `b`, in either order; never removes.
    pub fn add_span(&mut self, a: CivilDate, b: CivilDate) {
        let range = DateRange::new(a, b);
        self.days
            .extend(range.start.day_number()..=range.end.day_number());
    }

    pub fn contains(&self, day: CivilDate) -> bool {
        self.days.contains(&day.day_number())
    }

    /// Whether a trade closing at `timestamp_ms` closed on a picked day.
    pub fn contains_ms(&self, timestamp_ms: i64, tz: TzOffset) -> bool {
        self.contains(CivilDate::from_ms(timestamp_ms, tz))
    }

    pub fn is_empty(&self) -> bool {
        self.days.is_empty()
    }

    pub fn len(&self) -> usize {
        self.days.len()
    }

    pub fn first(&self) -> Option<CivilDate> {
        self.days.first().copied().map(CivilDate::from_day_number)
    }

    pub fn last(&self) -> Option<CivilDate> {
        self.days.last().copied().map(CivilDate::from_day_number)
    }

    /// Picked days, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = CivilDate> + '_ {
        self.days.iter().copied().map(CivilDate::from_day_number)
    }

    /// Consecutive picked days as closed spans, oldest first.
    pub fn runs(&self) -> Vec<DateRange> {
        let mut runs: Vec<DateRange> = Vec::new();
        for day in self.iter() {
            match runs.last_mut() {
                Some(run) if run.end.offset_days(1) == day => run.end = day,
                _ => runs.push(DateRange {
                    start: day,
                    end: day,
                }),
            }
        }
        runs
    }

    /// `Nov 24 to Nov 25 · 2 days` for one span; `Nov 12, Nov 24, Nov 25 ·
    /// 3 days` for a sparse set, with longer spans inside it joined by `to`
    /// (the proportional font has no arrow glyph). The year is spelled only
    /// when the set does not sit in one year.
    pub fn label(&self) -> String {
        let (Some(first), Some(last)) = (self.first(), self.last()) else {
            return "no days".to_owned();
        };
        let with_year = first.ymd().0 != last.ymd().0;
        let name = |day: CivilDate| {
            let (year, month, date) = day.ymd();
            if with_year {
                format!(
                    "{} {date} {year}",
                    quantick_engine::civil::month_abbr(month)
                )
            } else {
                format!("{} {date}", quantick_engine::civil::month_abbr(month))
            }
        };
        let runs = self.runs();
        let mut parts: Vec<String> = Vec::new();
        for run in runs.iter().take(LABEL_RUNS) {
            match run.days() {
                1 => parts.push(name(run.start)),
                2 => parts.extend([name(run.start), name(run.end)]),
                _ => parts.push(format!("{} to {}", name(run.start), name(run.end))),
            }
        }
        if runs.len() > LABEL_RUNS {
            parts.push("…".to_owned());
        }
        let separator = if runs.len() == 1 && runs[0].days() == 2 {
            " to "
        } else {
            ", "
        };
        let count = self.len();
        format!(
            "{} · {count} day{}",
            parts.join(separator),
            if count == 1 { "" } else { "s" }
        )
    }

    /// Read a list of `YYYY-MM-DD` days. A day not a real date in exactly that spelling,
    /// or more than [`MAX_LISTED_DAYS`] distinct days (refused as soon as the set passes
    /// the cap), refuses the whole list. Duplicates collapse; order does not matter.
    pub fn parse_list<S: AsRef<str>>(days: &[S]) -> Result<Self, DayListError> {
        let mut set = Self::default();
        for text in days {
            let text = text.as_ref();
            if text.len() > ISO_DATE_LEN {
                return Err(DayListError::TooLong(text.len()));
            }
            let day = parse_iso_date(text)
                .filter(|day| day.iso() == text)
                .ok_or_else(|| DayListError::NotADate(text.to_owned()))?;
            set.days.insert(day.day_number());
            if set.len() > MAX_LISTED_DAYS {
                return Err(DayListError::TooMany);
            }
        }
        Ok(set)
    }
}

/// `YYYY-MM-DD`: the longest entry a day list reads, and so the longest
/// one a refusal ever echoes.
pub const ISO_DATE_LEN: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DayListError {
    NotADate(String),
    /// An entry longer than [`ISO_DATE_LEN`] bytes, by its length alone.
    TooLong(usize),
    /// More than [`MAX_LISTED_DAYS`] distinct days.
    TooMany,
}

impl std::fmt::Display for DayListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotADate(text) => write!(f, "`{text}` is not a YYYY-MM-DD date"),
            Self::TooLong(bytes) => write!(
                f,
                "an entry of {bytes} bytes is not a YYYY-MM-DD date (at most {ISO_DATE_LEN})"
            ),
            Self::TooMany => write!(
                f,
                "more than {MAX_LISTED_DAYS} days named - use a period for a longer window"
            ),
        }
    }
}

/// The popover's one-click windows, each ending on the display clock's
/// today, which the caller supplies: this crate never reads a clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayPreset {
    Today,
    Yesterday,
    /// Monday of today's week through today.
    ThisWeek,
    /// The first of today's month through today.
    ThisMonth,
}

impl DayPreset {
    pub const ALL: [Self; 4] = [
        Self::Today,
        Self::Yesterday,
        Self::ThisWeek,
        Self::ThisMonth,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::ThisWeek => "This week",
            Self::ThisMonth => "This month",
        }
    }

    #[must_use]
    pub fn days(self, today: CivilDate) -> DaySet {
        match self {
            Self::Today => DaySet::single(today),
            Self::Yesterday => DaySet::single(today.offset_days(-1)),
            Self::ThisWeek => DaySet::span(today.offset_days(-today.weekday()), today),
            Self::ThisMonth => DaySet::span(today.month_start(), today),
        }
    }
}

/// The report grid's gesture state: the picked days, and the day the last
/// click landed on, where a Shift+click range starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DayPick {
    pub days: DaySet,
    anchor: Option<CivilDate>,
}

impl DayPick {
    /// Replace the whole set (a preset, a call, a clear); its newest day becomes the
    /// anchor, so a Shift+click right after "This week" grows the week.
    #[must_use]
    pub fn of(days: DaySet) -> Self {
        let anchor = days.last();
        Self { days, anchor }
    }

    /// A click toggles `day`; with `extend` (Shift) it adds every day from
    /// the last clicked day through this one, in either direction. A Shift
    /// click with nothing clicked yet adds just that day.
    pub fn click(&mut self, day: CivilDate, extend: bool) {
        match (extend, self.anchor) {
            (true, Some(anchor)) => self.days.add_span(anchor, day),
            (true, None) => self.days.add_span(day, day),
            (false, _) => self.days.toggle(day),
        }
        self.anchor = Some(day);
    }
}

/// The report's month grid between frames: whether its popover is open and
/// which month is on screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MonthPicker {
    pub open: bool,
    /// First day of the month on screen; `None` until the first draw picks
    /// the newest day that holds a trade.
    pub month: Option<CivilDate>,
}

/// Read a harness hook's report-calendar spec: `1` opens the popover with
/// nothing picked; otherwise a comma list of `YYYY-MM-DD` days and
/// `YYYY-MM-DD..YYYY-MM-DD` spans (either order) opens it with those picked.
/// Anything else is refused rather than guessed, so a typo reaches no calendar.
pub fn parse_days(spec: &str) -> Option<DaySet> {
    let spec = spec.trim();
    if spec == "1" {
        return Some(DaySet::default());
    }
    let day = |text: &str| parse_iso_date(text.trim());
    let mut set = DaySet::default();
    for part in spec.split(',') {
        match part.split_once("..") {
            Some((start, end)) => set.add_span(day(start)?, day(end)?),
            None => {
                let day = day(part)?;
                set.add_span(day, day);
            }
        }
    }
    Some(set)
}

#[cfg(test)]
#[path = "calendar_tests.rs"]
mod calendar_tests;
