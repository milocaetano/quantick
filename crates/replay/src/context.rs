//! The context file: broker candles either side of a recorded session, so a
//! replay opens with the market's recent past visible.
//!
//! The candles are *not* tape: they are the broker's minute bars, and the
//! difference is carried rather than smoothed over (see [`ContextSeries`]).
//! They live in a sibling file per session, never in the trade rows.
//!
//! ```text
//! <replay folder>/
//!     WINQ26/
//!         2026-08-12.csv           ← the tape, print by print
//!         2026-08-12.context.csv   ← the minute candles before it
//! ```
//!
//! ```text
//! # quantick-context 1
//! # symbol=WINQ26
//! # timezone=-03:00
//! # interval_ms=60000
//! # complete=true
//! # source=MetaTrader 5 broker candles
//! Date,Time,Open,High,Low,Close,Volume,Trades
//! 2026-08-11,09:00:00.000,167500,167600,167450,167580,1234,0
//! ```
//!
//! Only the base interval (a minute) is stored; coarser timeframes are folds
//! computed in the app. The interval is written down, never assumed, so a
//! consumer resampling knows what it resamples *from*.

use std::path::{Path, PathBuf};

use quantick_engine::Bar;
use rust_decimal::Decimal;

use crate::format::{
    self, FormatError, FormatErrorKind, UtcOffset, parse_date, parse_decimal, parse_time,
};

pub const CONTEXT_FORMAT_NAME: &str = "quantick-context";

/// Version this build writes and reads.
pub const CONTEXT_FORMAT_VERSION: u32 = 1;

/// What a context file is called, relative to the session it belongs to:
/// `2026-08-12.csv` → `2026-08-12.context.csv`.
pub const CONTEXT_SUFFIX: &str = ".context.csv";

/// The column header this build writes. Columns are read by name, so the order
/// here is a convention and not a requirement.
pub const CANONICAL_CONTEXT_HEADER: &str = "Date,Time,Open,High,Low,Close,Volume,Trades";

/// Broker candles for the sessions around a recording.
///
/// - **No aggressor split exists.** `buy_volume` and `sell_volume` each carry
///   half the candle's volume, keeping [`Bar::volume`] exact and [`Bar::delta`]
///   identically zero, which reads as *not measured*, never as balanced.
/// - **`open_time` is the bucket start**, `close_time` the bucket end minus one
///   millisecond. An engine bar stamps its first and last trade instead, so
///   joining the two series must reconcile that seam explicitly.
/// - **Empty intervals are absent, not flat**: a carried-forward price would be
///   a fabricated one.
#[derive(Debug, Clone)]
pub struct ContextSeries {
    /// Instrument, from the `# symbol=` line.
    pub symbol: Option<String>,
    /// Offset the `Date`/`Time` columns are expressed in.
    pub timezone: UtcOffset,
    /// What one candle covers, in milliseconds. Declared, never inferred.
    pub interval_ms: i64,
    /// Whether the file covers the whole span its writer set out to fetch.
    ///
    /// `false` means the answer is *known* short (download cancelled, broker
    /// stopped answering, block clipped to a cap). A young instrument with fewer
    /// candles is complete; the bar count cannot tell the two apart.
    pub complete: bool,
    /// Where the candles came from (free text, shown to the trader).
    pub source: Option<String>,
    /// Candles ascending by `open_time`.
    pub bars: Vec<Bar>,
}

impl ContextSeries {
    /// Timestamp of the first candle's bucket start, in epoch milliseconds.
    #[must_use]
    pub fn start_ms(&self) -> Option<i64> {
        self.bars.first().map(|b| b.open_time)
    }

    /// Timestamp of the last candle's bucket end, in epoch milliseconds.
    #[must_use]
    pub fn end_ms(&self) -> Option<i64> {
        self.bars.last().map(|b| b.close_time)
    }
}

/// The context file belonging to a session file:
/// `…/2026-08-12.csv` → `…/2026-08-12.context.csv`. A name not ending in the
/// session extension gets the suffix appended, so the mapping is total.
#[must_use]
pub fn context_path(session: &Path) -> PathBuf {
    let name = session
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let stem = name
        .strip_suffix(&format!(".{}", format::FILE_EXTENSION))
        .unwrap_or(&name);
    session.with_file_name(format!("{stem}{CONTEXT_SUFFIX}"))
}

/// Whether a file name is a context file rather than a session. The library
/// scan passes over these in silence: they belong to a session.
#[must_use]
pub fn is_context_file(path: &Path) -> bool {
    path.file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|n| n.ends_with(CONTEXT_SUFFIX))
}

struct ContextColumns {
    date: usize,
    time: usize,
    open: usize,
    high: usize,
    low: usize,
    close: usize,
    volume: usize,
    trades: Option<usize>,
    width: usize,
}

impl ContextColumns {
    fn parse(header: &str, line_no: usize) -> Result<Self, FormatError> {
        let names: Vec<String> = header
            .split(',')
            .map(|f| f.trim().to_ascii_lowercase())
            .collect();
        let find = |want: &str| names.iter().position(|n| n == want);
        let missing = |want: &str| {
            FormatError::at(
                line_no,
                FormatErrorKind::MissingColumn,
                format!("the header names no `{want}` column"),
            )
        };
        for want in ["date", "time", "open", "high", "low", "close", "volume"] {
            if names.iter().filter(|n| *n == want).count() > 1 {
                return Err(FormatError::at(
                    line_no,
                    FormatErrorKind::DuplicateColumn,
                    format!("the header names `{want}` more than once"),
                ));
            }
        }
        Ok(Self {
            date: find("date").ok_or_else(|| missing("Date"))?,
            time: find("time").ok_or_else(|| missing("Time"))?,
            open: find("open").ok_or_else(|| missing("Open"))?,
            high: find("high").ok_or_else(|| missing("High"))?,
            low: find("low").ok_or_else(|| missing("Low"))?,
            close: find("close").ok_or_else(|| missing("Close"))?,
            volume: find("volume").ok_or_else(|| missing("Volume"))?,
            trades: find("trades"),
            width: names.len(),
        })
    }
}

/// Read a context file.
///
/// # Errors
///
/// [`FormatError`] naming the line and what to change, on any malformed
/// header, column or row.
pub fn parse_context(text: &str) -> Result<ContextSeries, FormatError> {
    let text = format::strip_bom(text);
    let mut symbol = None;
    let mut timezone = UtcOffset::UTC;
    let mut interval_ms = None;
    let mut complete = true;
    let mut source = None;
    let mut columns = None;
    let mut header_line = 0;

    let mut lines = text.lines().enumerate();
    for (index, raw) in lines.by_ref() {
        let line = raw.trim();
        let line_no = index + 1;
        if line.is_empty() {
            continue;
        }
        if let Some(meta) = line.strip_prefix('#') {
            let meta = meta.trim();
            let Some((key, value)) = meta.split_once('=') else {
                continue;
            };
            match key.trim() {
                "symbol" => symbol = Some(value.trim().to_string()),
                "timezone" => {
                    timezone = UtcOffset::parse(value.trim()).ok_or_else(|| {
                        FormatError::at(
                            line_no,
                            FormatErrorKind::Timezone,
                            format!("`{}` is not a fixed UTC offset", value.trim()),
                        )
                    })?;
                }
                "interval_ms" => {
                    let parsed: i64 = value.trim().parse().map_err(|_| {
                        FormatError::at(
                            line_no,
                            FormatErrorKind::Interval,
                            format!("`{}` is not a whole number of milliseconds", value.trim()),
                        )
                    })?;
                    if parsed <= 0 {
                        return Err(FormatError::at(
                            line_no,
                            FormatErrorKind::Interval,
                            format!("an interval of {parsed} ms covers no time"),
                        ));
                    }
                    interval_ms = Some(parsed);
                }
                "complete" => complete = !value.trim().eq_ignore_ascii_case("false"),
                "source" => source = Some(value.trim().to_string()),
                _ => {}
            }
            continue;
        }
        header_line = line_no;
        columns = Some(ContextColumns::parse(line, line_no)?);
        break;
    }

    let Some(columns) = columns else {
        return Err(FormatError::at(
            0,
            FormatErrorKind::MissingHeader,
            format!("no column header; expected `{CANONICAL_CONTEXT_HEADER}`"),
        ));
    };
    // Declared, never guessed: a wrong assumption would misplace every bucket.
    let Some(interval_ms) = interval_ms else {
        return Err(FormatError::at(
            header_line,
            FormatErrorKind::Interval,
            "no `# interval_ms=` line; the candle interval must be declared".to_string(),
        ));
    };

    let mut bars: Vec<Bar> = Vec::new();
    for (index, raw) in lines {
        let line = raw.trim();
        let line_no = index + 1;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if fields.len() < columns.width {
            return Err(FormatError::at(
                line_no,
                FormatErrorKind::FieldCount,
                format!(
                    "{} fields, but the header declared {}",
                    fields.len(),
                    columns.width
                ),
            ));
        }
        let date_ms = parse_date(fields[columns.date], line_no)?;
        let time_ms = parse_time(fields[columns.time], line_no)?;
        // Wall clock in the file's declared offset, back to epoch UTC.
        let open_time = date_ms
            .saturating_add(time_ms)
            .saturating_sub(timezone.millis());
        let volume = parse_decimal(fields[columns.volume], "Volume", line_no)?;
        // Halved: see `ContextSeries` for why delta must read as "not measured".
        let half = volume / Decimal::TWO;
        let trade_count = match columns.trades {
            // 0 means "not reported", not "no trades": a candle with no trades
            // is never written at all.
            None => 0,
            Some(at) if fields[at].is_empty() => 0,
            Some(at) => fields[at].parse::<u64>().map_err(|e| {
                FormatError::at(
                    line_no,
                    FormatErrorKind::Number,
                    format!("Trades `{}`: {e}", fields[at]),
                )
            })?,
        };
        let bar = Bar {
            open_time,
            close_time: open_time + interval_ms - 1,
            open: parse_decimal(fields[columns.open], "Open", line_no)?,
            high: parse_decimal(fields[columns.high], "High", line_no)?,
            low: parse_decimal(fields[columns.low], "Low", line_no)?,
            close: parse_decimal(fields[columns.close], "Close", line_no)?,
            buy_volume: half,
            sell_volume: volume - half,
            trade_count,
        };
        if let Some(previous) = bars.last()
            && bar.open_time <= previous.open_time
        {
            return Err(FormatError::at(
                line_no,
                FormatErrorKind::OutOfOrder,
                format!(
                    "this candle opens at {}, the one above it at {}",
                    bar.open_time, previous.open_time
                ),
            ));
        }
        bars.push(bar);
    }

    Ok(ContextSeries {
        symbol,
        timezone,
        interval_ms,
        complete,
        source,
        bars,
    })
}

pub struct ContextHeader {
    pub symbol: String,
    pub timezone: UtcOffset,
    pub interval_ms: i64,
    /// Whether the writer got the whole span it asked for.
    pub complete: bool,
    pub source: Option<String>,
}

/// Write a context file: metadata block, column header, one row per candle.
#[must_use]
pub fn write_context(header: &ContextHeader, bars: &[Bar]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(128 + bars.len() * 56);
    let _ = writeln!(out, "# {CONTEXT_FORMAT_NAME} {CONTEXT_FORMAT_VERSION}");
    let _ = writeln!(out, "# symbol={}", header.symbol);
    let _ = writeln!(out, "# timezone={}", header.timezone.label());
    let _ = writeln!(out, "# interval_ms={}", header.interval_ms);
    let _ = writeln!(out, "# complete={}", header.complete);
    if let Some(source) = &header.source {
        let _ = writeln!(out, "# source={source}");
    }
    let _ = writeln!(out, "{CANONICAL_CONTEXT_HEADER}");
    for bar in bars {
        let (date, time) = format::format_datetime(bar.open_time, header.timezone);
        let _ = writeln!(
            out,
            "{date},{time},{},{},{},{},{},{}",
            bar.open,
            bar.high,
            bar.low,
            bar.close,
            bar.buy_volume + bar.sell_volume,
            bar.trade_count
        );
    }
    out
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod context_tests;
