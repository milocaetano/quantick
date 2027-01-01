//! The quantick market-replay tick file: one executed trade per line, CSV, in
//! chronological order, preceded by `#` metadata lines.
//!
//! ```text
//! # quantick-replay 1
//! # symbol=WINJ26
//! # timezone=-03:00
//! # side_source=bid_ask
//! Date,Time,Price,Bid,Ask,Volume,Side
//! 2026-03-16,10:01:08.000,182035,182030,182035,12,B
//! 2026-03-16,10:01:09.000,182025,182025,182030,4,S
//! ```
//!
//! # Columns
//!
//! The header is parsed into a [`ColumnMap`]: column *order* is free and unknown
//! columns are ignored, so a future quantick can read a new column without
//! invalidating a recorded session.
//!
//! # Timestamps
//!
//! `Date`/`Time` are wall-clock in the exchange's timezone, declared by
//! `# timezone=` (e.g. `-03:00` for B3); downstream everything is epoch ms UTC.
//! A file with no `timezone=` line is read as UTC.
//!
//! # Holes
//!
//! A writer that looked for missing trades says so: one `# gap=from,to` line
//! (epoch ms: the last print before the hole and the first after it) per
//! stretch missing, or one empty `# gap=` line when it found none. A file with
//! no `gap=` line was never checked, which is not the same as complete.
//!
//! # Aggressor side
//!
//! `Side` is the **aggressor**: `B` when the buyer crossed the spread, `S` when
//! the seller did. Never `A`/`B` for "at ask"/"at bid": that vocabulary inverts
//! between vendors. Where the side was inferred, `# side_source=` says so.

use std::fmt::Write as _;
use std::str::FromStr as _;

use quantick_engine::civil::{CivilDate, DAY_MS, civil_from_days, days_from_civil};
use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

/// Name written on the first metadata line, and looked for when identifying a
/// file as a quantick replay session.
pub const FORMAT_NAME: &str = "quantick-replay";

/// Version of the layout described in this module.
pub const FORMAT_VERSION: u32 = 1;

pub const FILE_EXTENSION: &str = "csv";

/// The header line [`write_header`] emits. Reading accepts any column order.
pub const CANONICAL_HEADER: &str = "Date,Time,Price,Bid,Ask,Volume,Side";

/// The format, explained for a person who just picked the wrong folder. Shown
/// verbatim in the UI next to whatever went wrong.
pub const FORMAT_HELP: &str = "\
Expected layout — one folder per instrument, one CSV per session day:

    <replay folder>/
        WINJ26/
            20260316.csv
            20260317.csv

Files named SYMBOL-YYYYMMDD.csv directly in the folder are read too.

Each file holds one executed trade per line, oldest first:

    # quantick-replay 1
    # symbol=WINJ26
    # timezone=-03:00
    Date,Time,Price,Bid,Ask,Volume,Side
    2026-03-16,10:01:08.000,182035,182030,182035,12,B

Required columns: Date, Time, Price, Volume, Side.
Optional columns: Bid, Ask, Id. Any other column is ignored.
Date is YYYY-MM-DD, Time is HH:MM:SS or HH:MM:SS.mmm, in the timezone declared
by the `# timezone=` line (UTC when absent).
Side is the aggressor: B when the buyer lifted the offer, S when the seller hit
the bid.

Recordings you already have can be converted with:
    cargo run -p quantick-replay --example import_mt5_ndjson -- \\
        --in <recording.ndjson> --out <replay folder>";

/// A fixed offset from UTC, in minutes, as declared by `# timezone=`. Fixed on
/// purpose: a DST rule applied to exchange-stamped prints would move them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtcOffset(i32);

impl UtcOffset {
    /// No offset — the default when a file declares no timezone.
    pub const UTC: Self = Self(0);

    /// An offset of `minutes` east of UTC, if it is within ±24 h.
    #[must_use]
    pub fn from_minutes(minutes: i32) -> Option<Self> {
        (-1440..=1440).contains(&minutes).then_some(Self(minutes))
    }

    /// Parse `UTC`, `Z`, `+HH:MM`, `-HH:MM`, `-HHMM` or `-HH`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.eq_ignore_ascii_case("utc") || text.eq_ignore_ascii_case("z") {
            return Some(Self::UTC);
        }
        let (sign, rest) = match text.as_bytes().first()? {
            b'+' => (1, &text[1..]),
            b'-' => (-1, &text[1..]),
            _ => (1, text),
        };
        let (hh, mm) = match rest.split_once(':') {
            Some((h, m)) => (h, m),
            None => match rest.len() {
                4 => rest.split_at(2),
                1 | 2 => (rest, "0"),
                _ => return None,
            },
        };
        let hours: i32 = hh.parse().ok()?;
        let minutes: i32 = mm.parse().ok()?;
        if !(0..=59).contains(&minutes) {
            return None;
        }
        Self::from_minutes(sign * (hours * 60 + minutes))
    }

    #[must_use]
    pub fn minutes(self) -> i32 {
        self.0
    }

    /// Milliseconds east of UTC, for epoch conversion.
    #[must_use]
    pub fn millis(self) -> i64 {
        i64::from(self.0) * 60_000
    }

    /// The canonical `±HH:MM` rendering (`UTC` for zero).
    #[must_use]
    pub fn label(self) -> String {
        if self.0 == 0 {
            return "UTC".to_string();
        }
        let sign = if self.0 < 0 { '-' } else { '+' };
        let abs = self.0.abs();
        format!("{sign}{:02}:{:02}", abs / 60, abs % 60)
    }
}

impl Default for UtcOffset {
    fn default() -> Self {
        Self::UTC
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatErrorKind {
    /// The file holds no data rows at all.
    Empty,
    /// No header line naming the columns.
    MissingHeader,
    /// The header omits a column the format requires.
    MissingColumn,
    /// The header names the same column twice.
    DuplicateColumn,
    /// A row has fewer fields than the header declared.
    FieldCount,
    /// `Date` is not `YYYY-MM-DD`, or names a day that does not exist.
    Date,
    /// `Time` is not `HH:MM:SS[.mmm]`.
    Time,
    /// `Price` or `Volume` is not a number.
    Number,
    /// `Side` is not a recognised aggressor token.
    Side,
    /// A row is stamped before the row above it.
    OutOfOrder,
    /// `# timezone=` does not name a fixed UTC offset.
    Timezone,
    /// `# gap=` is neither empty nor `from,to`.
    Gap,
    /// `# interval_ms=` is missing, or does not name a positive whole number
    /// of milliseconds. Context files only (see [`crate::context`]).
    Interval,
}

impl FormatErrorKind {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            FormatErrorKind::Empty => "empty",
            FormatErrorKind::MissingHeader => "missing_header",
            FormatErrorKind::MissingColumn => "missing_column",
            FormatErrorKind::DuplicateColumn => "duplicate_column",
            FormatErrorKind::FieldCount => "field_count",
            FormatErrorKind::Date => "bad_date",
            FormatErrorKind::Time => "bad_time",
            FormatErrorKind::Number => "bad_number",
            FormatErrorKind::Side => "bad_side",
            FormatErrorKind::OutOfOrder => "out_of_order",
            FormatErrorKind::Timezone => "bad_timezone",
            FormatErrorKind::Gap => "bad_gap",
            FormatErrorKind::Interval => "bad_interval",
        }
    }

    #[must_use]
    pub fn advice(self) -> &'static str {
        match self {
            FormatErrorKind::Empty => "Add at least one trade row below the header.",
            FormatErrorKind::MissingHeader => {
                "Add the column header line above the rows, e.g. `Date,Time,Price,Bid,Ask,Volume,Side`."
            }
            FormatErrorKind::MissingColumn => {
                "Name every required column in the header: Date, Time, Price, Volume, Side."
            }
            FormatErrorKind::DuplicateColumn => {
                "Keep one column per name; rename or drop the repeated one."
            }
            FormatErrorKind::FieldCount => {
                "Give every row the same number of comma-separated fields as the header."
            }
            FormatErrorKind::Date => "Write dates as YYYY-MM-DD, e.g. 2026-03-16.",
            FormatErrorKind::Time => "Write times as HH:MM:SS or HH:MM:SS.mmm, e.g. 10:01:08.250.",
            FormatErrorKind::Number => "Use a plain decimal number, e.g. 182035 or 182035.5.",
            FormatErrorKind::Side => {
                "Use B for a buyer-initiated trade and S for a seller-initiated one."
            }
            FormatErrorKind::OutOfOrder => {
                "Sort the rows oldest first; a replay plays time forward only."
            }
            FormatErrorKind::Timezone => {
                "Declare the offset as `# timezone=-03:00`, or drop the line to mean UTC."
            }
            FormatErrorKind::Gap => {
                "Write a hole as `# gap=from,to` in epoch ms, or `# gap=` alone for none."
            }
            FormatErrorKind::Interval => {
                "Declare what one candle covers as `# interval_ms=60000`; it is never assumed."
            }
        }
    }
}

/// A problem in a replay file, located at a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatError {
    /// 1-based line number; `0` when the problem is the file as a whole.
    pub line: usize,
    pub kind: FormatErrorKind,
    /// What was found, in the file's own words.
    pub detail: String,
}

impl FormatError {
    #[must_use]
    pub fn at(line: usize, kind: FormatErrorKind, detail: impl Into<String>) -> Self {
        Self {
            line,
            kind,
            detail: detail.into(),
        }
    }

    #[must_use]
    pub fn advice(&self) -> &'static str {
        self.kind.advice()
    }
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line == 0 {
            write!(f, "{}", self.detail)
        } else {
            write!(f, "line {}: {}", self.line, self.detail)
        }
    }
}

impl std::error::Error for FormatError {}

/// Where each field sits on a row, resolved once from the header line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMap {
    date: usize,
    time: usize,
    price: usize,
    volume: usize,
    side: usize,
    bid: Option<usize>,
    ask: Option<usize>,
    id: Option<usize>,
    width: usize,
    /// Header names that quantick does not read, kept so the UI can say what
    /// was ignored rather than silently dropping data.
    ignored: Vec<String>,
}

impl ColumnMap {
    /// Resolve the header line at `line_no` into field positions.
    ///
    /// # Errors
    ///
    /// [`FormatErrorKind::MissingColumn`] when a required column is absent,
    /// [`FormatErrorKind::DuplicateColumn`] when one is named twice.
    pub fn parse(header: &str, line_no: usize) -> Result<Self, FormatError> {
        let mut date = None;
        let mut time = None;
        let mut price = None;
        let mut volume = None;
        let mut side = None;
        let mut bid = None;
        let mut ask = None;
        let mut id = None;
        let mut ignored = Vec::new();
        let mut width = 0;

        for (index, raw) in header.split(',').enumerate() {
            width = index + 1;
            let name = raw.trim().trim_matches('"').to_ascii_lowercase();
            let slot = match name.as_str() {
                "date" => &mut date,
                "time" => &mut time,
                "price" | "last" => &mut price,
                "volume" | "size" | "qty" | "quantity" => &mut volume,
                "side" | "aggressor" => &mut side,
                "bid" | "bidprice" | "bid_price" => &mut bid,
                "ask" | "askprice" | "ask_price" | "offer" => &mut ask,
                "id" | "trade_id" | "tradeid" => &mut id,
                _ => {
                    if !name.is_empty() {
                        ignored.push(raw.trim().to_string());
                    }
                    continue;
                }
            };
            if slot.is_some() {
                return Err(FormatError::at(
                    line_no,
                    FormatErrorKind::DuplicateColumn,
                    format!("column `{}` appears more than once", raw.trim()),
                ));
            }
            *slot = Some(index);
        }

        // A semicolon- or tab-separated export reads as one long column; name
        // the real problem instead of "no `Date` column".
        if !header.contains(',')
            && let Some(separator) = ['\t', ';', '|'].into_iter().find(|s| header.contains(*s))
        {
            let shown = if separator == '\t' {
                "a tab".to_string()
            } else {
                format!("`{separator}`")
            };
            return Err(FormatError::at(
                line_no,
                FormatErrorKind::MissingColumn,
                format!("this file separates columns with {shown}, not a comma"),
            ));
        }

        let required = |slot: Option<usize>, name: &str| -> Result<usize, FormatError> {
            slot.ok_or_else(|| {
                FormatError::at(
                    line_no,
                    FormatErrorKind::MissingColumn,
                    format!("header has no `{name}` column"),
                )
            })
        };

        Ok(Self {
            date: required(date, "Date")?,
            time: required(time, "Time")?,
            price: required(price, "Price")?,
            volume: required(volume, "Volume")?,
            side: required(side, "Side")?,
            bid,
            ask,
            id,
            width,
            ignored,
        })
    }

    /// The highest field index the map reads, for the row-width check.
    #[must_use]
    fn needed_width(&self) -> usize {
        [
            Some(self.date),
            Some(self.time),
            Some(self.price),
            Some(self.volume),
            Some(self.side),
            self.bid,
            self.ask,
            self.id,
        ]
        .into_iter()
        .flatten()
        .max()
        .map_or(0, |max| max + 1)
    }

    #[must_use]
    pub fn width(&self) -> usize {
        self.width
    }

    #[must_use]
    pub fn ignored(&self) -> &[String] {
        &self.ignored
    }

    /// Whether the file carries a bid/ask quote alongside each print.
    #[must_use]
    pub fn has_quotes(&self) -> bool {
        self.bid.is_some() && self.ask.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHeader {
    /// Format version from `# quantick-replay <n>`, when present.
    pub version: Option<u32>,
    pub symbol: Option<String>,
    /// Offset the `Date`/`Time` columns are expressed in.
    pub timezone: UtcOffset,
    /// Whether the file actually declared the timezone (vs defaulting to UTC).
    pub timezone_declared: bool,
    /// How the recorder decided the aggressor side, from `# side_source=`.
    pub side_source: Option<String>,
    /// The `# gap=` stretches in time order; `None` when never checked.
    pub gaps: Option<Vec<(i64, i64)>>,
    pub columns: ColumnMap,
    /// 1-based line number of the column header.
    pub header_line: usize,
}

/// Read the metadata block and column header from the start of a file, without
/// parsing a single trade.
///
/// # Errors
///
/// [`FormatErrorKind::MissingHeader`] when no column header is found,
/// [`FormatErrorKind::Timezone`] on an undecodable offset, plus anything
/// [`ColumnMap::parse`] rejects.
pub fn parse_header(text: &str) -> Result<FileHeader, FormatError> {
    let text = strip_bom(text);
    let mut version = None;
    let mut symbol = None;
    let mut timezone = UtcOffset::UTC;
    let mut timezone_declared = false;
    let mut side_source = None;
    let mut gaps: Option<Vec<(i64, i64)>> = None;

    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let line_no = index + 1;
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            let comment = comment.trim();
            if let Some(rest) = comment
                .strip_prefix(FORMAT_NAME)
                .map(str::trim)
                .filter(|rest| !rest.starts_with('-'))
            {
                version = rest.parse().ok();
                continue;
            }
            let Some((key, value)) = comment.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "symbol" | "instrument" => symbol = Some(value.to_string()),
                "timezone" | "tz" | "utc_offset" => {
                    timezone = UtcOffset::parse(value).ok_or_else(|| {
                        FormatError::at(
                            line_no,
                            FormatErrorKind::Timezone,
                            format!("`{value}` is not a fixed UTC offset"),
                        )
                    })?;
                    timezone_declared = true;
                }
                "side_source" | "aggressor_source" => side_source = Some(value.to_string()),
                "gap" => {
                    let found = gaps.get_or_insert_default();
                    if !value.is_empty() {
                        found.push(parse_gap(value).ok_or_else(|| {
                            let detail = format!("`{value}` is not `from,to` in epoch ms");
                            FormatError::at(line_no, FormatErrorKind::Gap, detail)
                        })?);
                    }
                }
                _ => {}
            }
            continue;
        }
        // First non-comment line is the column header.
        if let Some(found) = gaps.as_mut() {
            found.sort_unstable_by_key(|&(_, to)| to);
        }
        return Ok(FileHeader {
            version,
            symbol,
            timezone,
            timezone_declared,
            side_source,
            gaps,
            columns: ColumnMap::parse(line, line_no)?,
            header_line: line_no,
        });
    }

    Err(FormatError::at(
        0,
        FormatErrorKind::MissingHeader,
        "no column header line found".to_string(),
    ))
}

/// One `from,to` of a `# gap=` line.
fn parse_gap(value: &str) -> Option<(i64, i64)> {
    let (from, to) = value.split_once(',')?;
    let (from, to) = (from.trim().parse().ok()?, to.trim().parse().ok()?);
    (from <= to).then_some((from, to))
}

/// The bid/ask quote recorded alongside a print, when the file carries one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quote {
    /// Best bid at the time of the print.
    pub bid: Decimal,
    /// Best ask at the time of the print.
    pub ask: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFile {
    pub header: FileHeader,
    /// Trades, in file order (oldest first).
    pub trades: Vec<Trade>,
    /// Quotes parallel to `trades`, when requested and available.
    pub quotes: Vec<Quote>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ParseOptions {
    /// Also collect the `Bid`/`Ask` columns into [`ParsedFile::quotes`]. Off by
    /// default: nothing reads quotes for a multi-million-row session yet.
    pub keep_quotes: bool,
}

/// Parse a whole replay file.
///
/// Trades come out in file order with `agg_id` from the `Id` column, else the
/// print's sequence number in the file. Rows must be chronologically
/// non-decreasing; the first row that steps backwards is an error.
///
/// # Errors
///
/// The first [`FormatError`] encountered, carrying its 1-based line number.
pub fn parse_file(text: &str, options: ParseOptions) -> Result<ParsedFile, FormatError> {
    let text = strip_bom(text);
    let header = parse_header(text)?;
    let columns = &header.columns;
    let needed = columns.needed_width();
    let tz_ms = header.timezone.millis();
    let want_quotes = options.keep_quotes && columns.has_quotes();

    // ~60 bytes per row is the shape of a real B3 session.
    let estimate = text.len() / 60;
    let mut trades = Vec::with_capacity(estimate);
    let mut quotes = if want_quotes {
        Vec::with_capacity(estimate)
    } else {
        Vec::new()
    };

    let mut fields: Vec<&str> = Vec::with_capacity(columns.width().max(needed));
    let mut last_ms = i64::MIN;
    let mut sequence: u64 = 0;

    for (index, raw) in text.lines().enumerate().skip(header.header_line) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line_no = index + 1;

        fields.clear();
        fields.extend(line.split(','));
        if fields.len() < needed {
            return Err(FormatError::at(
                line_no,
                FormatErrorKind::FieldCount,
                format!(
                    "row has {} field(s); the header declares {}",
                    fields.len(),
                    columns.width()
                ),
            ));
        }

        let date_ms = parse_date(fields[columns.date].trim(), line_no)?;
        let time_ms = parse_time(fields[columns.time].trim(), line_no)?;
        let timestamp_ms = date_ms.saturating_add(time_ms).saturating_sub(tz_ms);
        if timestamp_ms < last_ms {
            return Err(FormatError::at(
                line_no,
                FormatErrorKind::OutOfOrder,
                format!(
                    "{} {} is older than the row above it",
                    fields[columns.date].trim(),
                    fields[columns.time].trim()
                ),
            ));
        }
        last_ms = timestamp_ms;

        let price = parse_decimal(fields[columns.price].trim(), "Price", line_no)?;
        let quantity = parse_decimal(fields[columns.volume].trim(), "Volume", line_no)?;
        let side = parse_side(fields[columns.side].trim(), line_no)?;

        sequence += 1;
        let agg_id = match columns.id {
            Some(at) => fields[at].trim().parse::<u64>().unwrap_or(sequence),
            None => sequence,
        };

        if want_quotes {
            let bid = columns
                .bid
                .map(|at| parse_decimal(fields[at].trim(), "Bid", line_no))
                .transpose()?;
            let ask = columns
                .ask
                .map(|at| parse_decimal(fields[at].trim(), "Ask", line_no))
                .transpose()?;
            if let (Some(bid), Some(ask)) = (bid, ask) {
                quotes.push(Quote { bid, ask });
            }
        }

        trades.push(Trade {
            agg_id,
            timestamp_ms,
            price,
            quantity,
            side,
        });
    }

    if trades.is_empty() {
        return Err(FormatError::at(
            0,
            FormatErrorKind::Empty,
            "file has a header but no trade rows".to_string(),
        ));
    }

    Ok(ParsedFile {
        header,
        trades,
        quotes,
    })
}

/// Drop a UTF-8 byte-order mark, if the file opens with one. Windows tools add
/// one in front of the first `#`, and the file would then be rejected for a
/// missing `Date` column.
pub(crate) fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Milliseconds at midnight UTC of a `YYYY-MM-DD` date. Shared with
/// [`crate::context`] so both files agree on what a valid date is.
pub(crate) fn parse_date(text: &str, line_no: usize) -> Result<i64, FormatError> {
    let err = || {
        FormatError::at(
            line_no,
            FormatErrorKind::Date,
            format!("`{text}` is not a YYYY-MM-DD date"),
        )
    };
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(err());
    }
    let year: i64 = text[0..4].parse().map_err(|_| err())?;
    let month: i64 = text[5..7].parse().map_err(|_| err())?;
    let day: i64 = text[8..10].parse().map_err(|_| err())?;
    let date = CivilDate::from_ymd(year, month, day);
    // An impossible date normalises to another one, so it does not read back.
    if date.ymd() != (year, month, day) {
        return Err(err());
    }
    Ok(date.day_number() * DAY_MS)
}

/// Milliseconds since midnight of a `HH:MM:SS[.mmm]` time.
pub(crate) fn parse_time(text: &str, line_no: usize) -> Result<i64, FormatError> {
    let err = || {
        FormatError::at(
            line_no,
            FormatErrorKind::Time,
            format!("`{text}` is not a HH:MM:SS[.mmm] time"),
        )
    };
    let (clock, fraction) = match text.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (text, None),
    };
    let bytes = clock.as_bytes();
    if bytes.len() != 8 || bytes[2] != b':' || bytes[5] != b':' {
        return Err(err());
    }
    let hours: i64 = clock[0..2].parse().map_err(|_| err())?;
    let minutes: i64 = clock[3..5].parse().map_err(|_| err())?;
    let seconds: i64 = clock[6..8].parse().map_err(|_| err())?;
    // 60 is accepted as a leap second and clamped, the way exchange feeds stamp
    // them; 61 is a typo.
    if hours > 23 || minutes > 59 || seconds > 60 {
        return Err(err());
    }
    let millis = match fraction {
        None => 0,
        Some(fraction) => {
            if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return Err(err());
            }
            // Accept any precision; anything finer than a millisecond is
            // truncated, never rounded, so a re-export cannot drift forward.
            let digits = &fraction[..fraction.len().min(3)];
            let scale = 10i64.pow(3 - digits.len() as u32);
            digits.parse::<i64>().map_err(|_| err())? * scale
        }
    };
    Ok(((hours * 60 + minutes) * 60 + seconds.min(59)) * 1000 + millis)
}

pub(crate) fn parse_decimal(
    text: &str,
    column: &str,
    line_no: usize,
) -> Result<Decimal, FormatError> {
    Decimal::from_str(text).map_err(|e| {
        FormatError::at(
            line_no,
            FormatErrorKind::Number,
            format!("{column} `{text}`: {e}"),
        )
    })
}

fn parse_side(text: &str, line_no: usize) -> Result<Side, FormatError> {
    match text {
        "B" | "b" | "1" => return Ok(Side::Buy),
        "S" | "s" | "-1" => return Ok(Side::Sell),
        _ => {}
    }
    if text.eq_ignore_ascii_case("buy") {
        return Ok(Side::Buy);
    }
    if text.eq_ignore_ascii_case("sell") {
        return Ok(Side::Sell);
    }
    // `A`/`ASK` means "traded at the ask" in some exports and "ask-side
    // aggressor" in others, opposite sides, so it is rejected by name.
    let detail = if text.eq_ignore_ascii_case("a")
        || text.eq_ignore_ascii_case("ask")
        || text.eq_ignore_ascii_case("bid")
    {
        format!(
            "Side `{text}` is ambiguous — it names a price level, not the aggressor \
             (write B for a buyer-initiated trade, S for a seller-initiated one)"
        )
    } else if text.is_empty() {
        "Side is empty; every row must state the aggressor".to_string()
    } else {
        format!("Side `{text}` is not B or S")
    };
    Err(FormatError::at(line_no, FormatErrorKind::Side, detail))
}

/// A wall-clock reading: what a `Date`/`Time` pair says, with no timezone of its
/// own. Pair it with a [`UtcOffset`] to get an instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CivilTime {
    pub year: i64,
    /// Month, 1–12.
    pub month: u32,
    /// Day of month, 1–31.
    pub day: u32,
    /// Hour, 0–23.
    pub hour: u32,
    /// Minute, 0–59.
    pub minute: u32,
    /// Second, 0–59.
    pub second: u32,
    /// Millisecond, 0–999.
    pub milli: u32,
}

impl CivilTime {
    /// The instant this reading names when read at `offset`; the inverse of
    /// [`civil_parts`]. Out-of-range parts are not rejected here: callers
    /// reading untrusted text validate first (see [`parse_file`]).
    #[must_use]
    pub fn epoch_millis(self, offset: UtcOffset) -> i64 {
        let days = days_from_civil(self.year, i64::from(self.month), i64::from(self.day));
        let in_day =
            (i64::from(self.hour) * 3600 + i64::from(self.minute) * 60 + i64::from(self.second))
                * 1000
                + i64::from(self.milli);
        days.saturating_mul(86_400_000)
            .saturating_add(in_day)
            .saturating_sub(offset.millis())
    }

    /// The `Date` field, `YYYY-MM-DD`.
    #[must_use]
    pub fn date_field(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// The `Time` field, `HH:MM:SS.mmm`.
    #[must_use]
    pub fn time_field(self) -> String {
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            self.hour, self.minute, self.second, self.milli
        )
    }
}

/// Split an epoch-millisecond instant into the wall-clock reading seen at
/// `offset`.
#[must_use]
pub fn civil_parts(timestamp_ms: i64, offset: UtcOffset) -> CivilTime {
    let local = timestamp_ms.saturating_add(offset.millis());
    let days = local.div_euclid(86_400_000);
    let in_day = local.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    let seconds = in_day / 1000;
    CivilTime {
        year,
        month: month as u32,
        day: day as u32,
        hour: (seconds / 3600) as u32,
        minute: ((seconds % 3600) / 60) as u32,
        second: (seconds % 60) as u32,
        milli: (in_day % 1000) as u32,
    }
}

#[must_use]
pub fn format_datetime(timestamp_ms: i64, offset: UtcOffset) -> (String, String) {
    let civil = civil_parts(timestamp_ms, offset);
    (civil.date_field(), civil.time_field())
}

/// Metadata written above the column header by [`write_header`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteHeader {
    pub symbol: String,
    /// Offset the `Date`/`Time` columns are written in.
    pub timezone: UtcOffset,
    /// How the aggressor side was decided, recorded honestly.
    pub side_source: String,
    /// Where the rows came from, e.g. the recording file name.
    pub source: Option<String>,
}

#[must_use]
pub fn write_header(header: &WriteHeader) -> String {
    let mut out = String::with_capacity(256);
    let _ = writeln!(out, "# {FORMAT_NAME} {FORMAT_VERSION}");
    let _ = writeln!(out, "# symbol={}", header.symbol);
    let _ = writeln!(out, "# timezone={}", header.timezone.label());
    let _ = writeln!(out, "# side_source={}", header.side_source);
    if let Some(source) = &header.source {
        let _ = writeln!(out, "# source={source}");
    }
    out.push_str(CANONICAL_HEADER);
    out.push('\n');
    out
}

/// Append one trade row in [`CANONICAL_HEADER`] order.
///
/// `quote` supplies the `Bid`/`Ask` columns; without one they are written
/// empty, which reads back as "not recorded" rather than as a zero quote.
pub fn write_trade(out: &mut String, trade: &Trade, quote: Option<Quote>, offset: UtcOffset) {
    let (date, time) = format_datetime(trade.timestamp_ms, offset);
    let (bid, ask) = match quote {
        Some(q) => (q.bid.to_string(), q.ask.to_string()),
        None => (String::new(), String::new()),
    };
    let _ = writeln!(
        out,
        "{date},{time},{},{bid},{ask},{},{}",
        trade.price,
        trade.quantity,
        match trade.side {
            Side::Buy => 'B',
            Side::Sell => 'S',
        }
    );
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod format_tests;
