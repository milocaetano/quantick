//! `quantick-plugin-cedro replay`: the days the day tapes hold, written as quantick's replay
//! files, answered as [`ReplayAnswer`] lines on stderr.
//!
//! **Contract:** reads the tapes only: no login, no socket, no lock, nothing written under the
//! tape folders, so it may run while the bridge records. A file is written beside its
//! destination and renamed once whole, the tape last. A tape cannot prove it covers its
//! session's start and end, so no file says "no holes": it lists the recorded ones, or stays
//! unchecked.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use quantick_plugin_protocol::{PluginTradeSide, PluginTradeWire, ReplayAnswer, ReplayDay};
use rust_decimal::Decimal;

use crate::plugin_wire::current_brt_civil_date;
use crate::take_over::{self, TapeDirs};
use crate::tape_journal::{self, Merged, Recorded, add_lines, files_of, read_files};
use crate::time::{BRT_TO_UTC_OFFSET_MS, CivilDate, parse_yyyymmdd};

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;

/// Why a question could not be answered.
#[derive(Debug)]
struct Failure {
    headline: String,
    fix: &'static str,
    every_day: bool,
}

impl Failure {
    fn usage(what: &str) -> Self {
        Self {
            headline: format!("The download was asked with {what}"),
            fix: "Update quantick and this plugin.",
            every_day: true,
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self {
            headline: format!("A file could not be read or written: {error}"),
            fix: "Check the disk and the replay folder, then download again.",
            every_day: false,
        }
    }
}

#[derive(Debug)]
struct Request {
    /// As the tape files are named.
    symbol: String,
    out: PathBuf,
    /// The day to write and the sessions of candles before it; `None` probes.
    day: Option<(CivilDate, usize)>,
}

fn parse_day(text: &str) -> Option<CivilDate> {
    let mut parts = text.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let whole = parts.next().is_none();
    parse_yyyymmdd(&format!("{year}{month}{day}")).filter(|_| whole)
}

fn day_text(date: CivilDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

fn request(mut args: impl Iterator<Item = String>) -> Result<Request, Failure> {
    let (mut symbol, mut out, mut day, mut sessions, mut probe) = (None, None, None, 0, false);
    while let Some(flag) = args.next() {
        if flag == "--probe" {
            probe = true;
            continue;
        }
        let value = args
            .next()
            .ok_or_else(|| Failure::usage("an option without value"))?;
        match flag.as_str() {
            "--symbol" => symbol = Some(value.to_ascii_uppercase()),
            "--out" => out = Some(PathBuf::from(value)),
            "--day" => {
                day = Some(parse_day(&value).ok_or_else(|| Failure::usage("a day that is none"))?);
            }
            "--context-sessions" => {
                sessions = value
                    .parse()
                    .map_err(|_| Failure::usage("a bad session count"))?;
            }
            _ => return Err(Failure::usage("an unknown option")),
        }
    }
    // It names files, so nothing but letters and digits.
    let symbol = symbol
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .ok_or_else(|| Failure::usage("no usable symbol"))?;
    if !probe && day.is_none() {
        return Err(Failure::usage("neither a day nor a probe"));
    }
    Ok(Request {
        symbol,
        out: out.ok_or_else(|| Failure::usage("no folder"))?,
        day: day.filter(|_| !probe).map(|day| (day, sessions)),
    })
}

/// The dates `symbol` has a tape of, ascending, and the size of each tape.
fn recorded_days(dirs: &TapeDirs, symbol: &str) -> io::Result<BTreeMap<CivilDate, u64>> {
    let mut days = BTreeMap::new();
    for root in std::iter::once(&dirs.dir).chain(&dirs.old) {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let tape = entry.path().join(format!("{symbol}.tape"));
            if let Some(date) = entry.file_name().to_str().and_then(parse_yyyymmdd)
                && let Ok(held) = fs::metadata(tape)
                && held.is_file()
                && held.len() > 0
            {
                days.entry(date).or_insert(held.len());
            }
        }
    }
    Ok(days)
}

/// Every print of the day once, oldest first, and its recorded gaps, as the live path merges
/// them. A last line still being written is left out, and an unreadable file is an error.
fn read_day(dirs: &TapeDirs, date: CivilDate, symbol: &str) -> io::Result<Merged> {
    let (read, failed) = read_files(files_of(&dirs.dir, dirs.old.as_deref(), date, symbol));
    if let Some(error) = failed {
        return Err(error);
    }
    let mut recorded = Recorded::default();
    for bytes in read {
        let whole = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
        add_lines(&mut recorded, &bytes[..whole]);
    }
    Ok(tape_journal::merge(recorded, Vec::new()))
}

/// Each print's side as the live chart shows it, and whether any had to be inferred: a print
/// with none stated sells on a lower price, keeps the last side on the same one, else buys.
/// quantick's plugin host applies this rule to live prints and this program cannot link it.
fn sides(prints: &[PluginTradeWire]) -> (Vec<PluginTradeSide>, bool) {
    let mut last: Option<(Decimal, PluginTradeSide)> = None;
    let mut inferred = false;
    let sides = prints.iter().map(|print| {
        let side = match (print.side, last) {
            (PluginTradeSide::Unknown, before) => {
                inferred = true;
                match before {
                    Some((price, _)) if print.price < price => PluginTradeSide::Sell,
                    Some((price, side)) if print.price == price => side,
                    _ => PluginTradeSide::Buy,
                }
            }
            (stated, _) => stated,
        };
        last = Some((print.price, side));
        side
    });
    (sides.collect(), inferred)
}

/// The exchange's date and clock at `ms`, as the files' `Date,Time` columns.
fn local(ms: i64) -> String {
    let local = ms.saturating_sub(BRT_TO_UTC_OFFSET_MS);
    let date = CivilDate::from_days_since_epoch(local.div_euclid(DAY_MS));
    let of_day = local.rem_euclid(DAY_MS);
    format!(
        "{},{:02}:{:02}:{:02}.{:03}",
        date.map_or_else(String::new, day_text),
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1_000 % 60,
        of_day % 1_000,
    )
}

/// `path` written by `write`, taking its name only once whole and on disk.
fn place(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let mut out = BufWriter::new(File::create(&part)?);
    write(&mut out)?;
    out.flush()?;
    out.get_ref().sync_all()?;
    drop(out);
    fs::rename(&part, path)
}

fn write_tape(path: &Path, symbol: &str, day: &Merged) -> io::Result<()> {
    let (sides, inferred) = sides(&day.trades);
    place(path, |out| {
        let rule = if inferred { "+tick_rule" } else { "" };
        write!(
            out,
            "# quantick-replay 1\n# symbol={symbol}\n# timezone=-03:00\n\
             # side_source=venue_flags{rule}\n# source=Cedro day tape recorded on this computer\n"
        )?;
        // Never an empty `gap=` line: that would claim the session whole.
        for gap in &day.gaps {
            writeln!(out, "# gap={},{}", gap.from_ms, gap.to_ms)?;
        }
        writeln!(out, "Date,Time,Price,Volume,Side")?;
        for (print, side) in day.trades.iter().zip(sides) {
            let side = if side == PluginTradeSide::Sell {
                'S'
            } else {
                'B'
            };
            let (at, price, quantity) = (local(print.timestamp_ms), print.price, print.quantity);
            writeln!(out, "{at},{price},{quantity},{side}")?;
        }
        Ok(())
    })
}

struct Candle {
    open: Decimal,
    high: Decimal,
    low: Decimal,
    close: Decimal,
    volume: Decimal,
    trades: u64,
}

/// Writes the minute candles of the last `sessions` recorded days before a day, and returns
/// how many there were. With none, writes nothing. Marked incomplete: no tape proves its day.
fn write_context(
    path: &Path,
    symbol: &str,
    dirs: &TapeDirs,
    earlier: &[CivilDate],
    sessions: usize,
) -> io::Result<usize> {
    let mut candles: BTreeMap<i64, Candle> = BTreeMap::new();
    let mut served = 0;
    for &date in earlier.iter().rev() {
        if served == sessions {
            break;
        }
        // A run-up day that cannot be read is left out; the day itself is still served.
        let Ok(day) = read_day(dirs, date, symbol) else {
            continue;
        };
        served += usize::from(!day.trades.is_empty());
        for print in day.trades {
            let minute = print.timestamp_ms - print.timestamp_ms.rem_euclid(MINUTE_MS);
            let candle = candles.entry(minute).or_insert(Candle {
                open: print.price,
                high: print.price,
                low: print.price,
                close: print.price,
                volume: Decimal::ZERO,
                trades: 0,
            });
            candle.high = candle.high.max(print.price);
            candle.low = candle.low.min(print.price);
            candle.close = print.price;
            candle.volume += print.quantity;
            candle.trades += 1;
        }
    }
    if served == 0 {
        return Ok(0);
    }
    place(path, |out| {
        write!(
            out,
            "# quantick-context 1\n# symbol={symbol}\n# timezone=-03:00\n\
             # interval_ms={MINUTE_MS}\n# complete=false\n\
             # source=Cedro day tapes recorded on this computer\n\
             Date,Time,Open,High,Low,Close,Volume,Trades\n"
        )?;
        for (minute, c) in &candles {
            writeln!(
                out,
                "{},{},{},{},{},{},{}",
                local(*minute),
                c.open,
                c.high,
                c.low,
                c.close,
                c.volume,
                c.trades
            )?;
        }
        Ok(())
    })?;
    Ok(served)
}

/// The answers to `request`. `today` is the running session's date, which is never served.
fn answer(
    request: &Request,
    dirs: &TapeDirs,
    today: CivilDate,
) -> Result<Vec<ReplayAnswer>, Failure> {
    let symbol = &request.symbol;
    let mut held = recorded_days(dirs, symbol)?;
    held.retain(|&day, _| day < today);
    let days: Vec<CivilDate> = held.keys().copied().collect();
    let none = || Failure {
        headline: format!("No finished day of {symbol} is recorded on this computer"),
        fix: "The plugin records while its feed is open; a day is offered after it ends.",
        every_day: true,
    };
    let Some((day, sessions)) = request.day else {
        if days.is_empty() {
            return Err(none());
        }
        let days = held.into_iter().map(|(day, bytes)| ReplayDay {
            day: day_text(day),
            detail: "trades".to_owned(),
            bytes: Some(bytes),
        });
        return Ok(vec![ReplayAnswer::Days {
            symbol: symbol.clone(),
            days: days.collect(),
        }]);
    };
    let missing = || Failure {
        headline: format!("{symbol} has no finished recording of {}", day_text(day)),
        fix: "Pick a day the calendar offers.",
        every_day: false,
    };
    let at = days.binary_search(&day).map_err(|_| missing())?;
    let recorded = read_day(dirs, day, symbol)?;
    if recorded.trades.is_empty() {
        return Err(missing());
    }
    let folder = request.out.join(symbol);
    fs::create_dir_all(&folder)?;
    let mut answers = Vec::new();
    if sessions > 0 {
        let path = folder.join(format!("{}.context.csv", day_text(day)));
        let served = write_context(&path, symbol, dirs, &days[..at], sessions)?;
        answers.push(ReplayAnswer::Context {
            sessions: u32::try_from(served).unwrap_or(u32::MAX),
            complete: served == sessions,
        });
    }
    // Last, because the tape is what makes the day exist.
    let tape = folder.join(format!("{}.csv", day_text(day)));
    write_tape(&tape, symbol, &recorded)?;
    // The page counts the day's prints from this.
    answers.push(ReplayAnswer::Progress {
        trades: recorded.trades.len() as u64,
        bytes: None,
        total_bytes: None,
    });
    answers.push(ReplayAnswer::Done { tape });
    Ok(answers)
}

fn say(answer: &ReplayAnswer) {
    if let Ok(line) = serde_json::to_string(answer) {
        eprintln!("{line}");
    }
}

/// Answers the question in `args`, what follows `replay` on the command line.
pub fn run(args: impl Iterator<Item = String>) -> ExitCode {
    let answers = request(args).and_then(|request| {
        let dirs = take_over::tape_dirs(
            std::env::var_os("CEDRO_TAPE_DIR"),
            take_over::data_dir().as_deref(),
            take_over::program_dir().as_deref(),
        )
        .ok_or_else(|| Failure::usage("no folder of recordings"))?;
        answer(&request, &dirs, current_brt_civil_date())
    });
    match answers {
        Ok(answers) => {
            answers.iter().for_each(say);
            ExitCode::SUCCESS
        }
        Err(failure) => {
            say(&ReplayAnswer::Failed {
                headline: failure.headline,
                fix: Some(failure.fix.to_owned()),
                every_day: failure.every_day,
                ask: None,
            });
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod replay_tests;
