//! `quantick-plugin-binance replay`: days of Binance's public archive for
//! quantick to replay. One question per run, answered as [`ReplayAnswer`]
//! lines on stderr.
//!
//! **Contract:** a day's files are written beside their destination and moved
//! into place only once whole and checked, the tape last, so a cancel (a
//! kill), a wrong checksum or a full disk leaves no day that looks whole. The
//! next run of the symbol removes what was left.

mod archive;
mod convert;

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read as _, Seek as _, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use flate2::CrcReader;
use flate2::bufread::DeflateDecoder;
use quantick_plugin_protocol::{ReplayAnswer, ReplayDay};
use tracing::warn;

use crate::klines::{BinanceKlineHttp, DAY_MS, KLINE_INTERVAL_1M, ONE_MINUTE_MS, fetch_history};
use crate::market::BinanceMarket;
use crate::quiet;
use archive::Archive;
use convert::Day;
use quantick_plugin_kit::session::wall_clock_ms;

/// Why a question could not be answered.
#[derive(Debug)]
enum Failure {
    /// quantick asked something this command does not take.
    Usage(String),
    /// The archive holds no day of this symbol.
    NoHistory(String),
    NotYet {
        day: String,
        newest: String,
    },
    BeforeMarket {
        symbol: String,
        first: String,
    },
    /// A hole in the archive itself.
    NoFile(String),
    /// HTTP 429 or 418, with the wait the host named.
    Silence(Option<u64>),
    Status(u16),
    Unreachable(String),
    /// The API stopped short of the candles before the day.
    Candles,
    Checksum,
    /// The file passed its checksum or not, and could not be read as a day.
    Broken(String),
    Disk(io::Error),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Disk(error)
    }
}

impl Failure {
    fn answer(self) -> ReplayAnswer {
        let again = "Download the day again.";
        let later = "Try again in a few minutes.";
        let (headline, fix, every_day) = match self {
            Self::Usage(what) => (what, "Update quantick and this plugin.".to_owned(), true),
            Self::NoHistory(symbol) => (
                format!("Binance publishes no history for {symbol}"),
                "Check the symbol.".to_owned(),
                true,
            ),
            Self::NotYet { day, newest } => (
                format!("Binance has not published {day} yet"),
                format!("The newest day is {newest}. A UTC day appears after it ends."),
                false,
            ),
            Self::BeforeMarket { symbol, first } => (
                format!("{symbol} has no data before {first}"),
                format!("Pick {first} or a later day."),
                false,
            ),
            Self::NoFile(day) => (
                format!("Binance's archive has no file for {day}"),
                "Pick another day.".to_owned(),
                false,
            ),
            Self::Silence(wait) => (
                "Binance asked for no more requests".to_owned(),
                match wait {
                    Some(seconds) => format!("Wait {seconds} s, then try again."),
                    None => later.to_owned(),
                },
                true,
            ),
            Self::Status(status) => (
                format!("Binance's archive answered HTTP {status}"),
                later.to_owned(),
                true,
            ),
            Self::Unreachable(error) => (
                format!("Binance's archive could not be reached: {error}"),
                "Check this machine's internet connection, then try again.".to_owned(),
                true,
            ),
            Self::Candles => (
                "Binance did not serve the candles before the day".to_owned(),
                later.to_owned(),
                true,
            ),
            Self::Checksum => (
                "The download does not match Binance's checksum".to_owned(),
                again.to_owned(),
                false,
            ),
            Self::Broken(what) => (
                format!("Binance's file could not be read: {what}"),
                again.to_owned(),
                false,
            ),
            Self::Disk(error) if error.kind() == io::ErrorKind::StorageFull => (
                "The disk is full".to_owned(),
                "Free some space, then download again.".to_owned(),
                true,
            ),
            Self::Disk(error) => (
                format!("The file could not be written: {error}"),
                "Check the replay folder can be written to.".to_owned(),
                true,
            ),
        };
        ReplayAnswer::Failed {
            headline,
            fix: Some(fix),
            every_day,
            ask: None,
        }
    }
}

impl From<quiet::Refused> for Failure {
    fn from(refused: quiet::Refused) -> Self {
        Self::Silence(refused.retry_after.map(|wait| wait.as_secs()))
    }
}

fn say(answer: &ReplayAnswer) {
    if let Ok(line) = serde_json::to_string(answer) {
        eprintln!("{line}");
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Request {
    market: BinanceMarket,
    /// As quantick names it: upper case, `.p` for a perpetual.
    symbol: String,
    out: PathBuf,
    /// The day to download and the sessions of candles before it; `None`
    /// probes.
    day: Option<(Day, u32)>,
}

fn request(mut args: impl Iterator<Item = String>) -> Result<Request, Failure> {
    let usage = |what: &str| Failure::Usage(format!("The download was asked with {what}"));
    let (mut symbol, mut out, mut day, mut sessions, mut probe) = (None, None, None, 0, false);
    while let Some(flag) = args.next() {
        if flag == "--probe" {
            probe = true;
            continue;
        }
        let value = args
            .next()
            .ok_or_else(|| usage("an option without value"))?;
        match flag.as_str() {
            "--symbol" => symbol = Some(value),
            "--out" => out = Some(PathBuf::from(value)),
            "--day" => day = Some(Day::parse(&value).ok_or_else(|| usage("a day that is none"))?),
            "--context-sessions" => {
                sessions = value.parse().map_err(|_| usage("a bad session count"))?;
            }
            _ => return Err(usage(&format!("an unknown option, {flag}"))),
        }
    }
    let symbol = symbol.ok_or_else(|| usage("no symbol"))?;
    let market = BinanceMarket::of(&symbol);
    // It names a folder and a URL path, so nothing but letters and digits.
    let wire = market.wire_symbol(&symbol);
    if wire.is_empty() || !wire.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Err(Failure::NoHistory(symbol));
    }
    if !probe && day.is_none() {
        return Err(usage("neither a day nor a probe"));
    }
    Ok(Request {
        market,
        symbol: market.display_symbol(&symbol),
        out: out.ok_or_else(|| usage("no folder"))?,
        day: day.filter(|_| !probe).map(|day| (day, sessions)),
    })
}

/// Answers the question in `args`, what follows `replay` on the command line.
pub async fn run(args: impl Iterator<Item = String>) -> ExitCode {
    match answer(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            say(&failure.answer());
            ExitCode::FAILURE
        }
    }
}

async fn answer(args: impl Iterator<Item = String>) -> Result<(), Failure> {
    let request = request(args)?;
    let archive = Archive::public();
    match request.day {
        Some((day, sessions)) => download(&archive, &request, day, sessions).await,
        None => {
            let days = held(&archive, &request).await?;
            say(&ReplayAnswer::Days {
                symbol: request.symbol,
                days,
            });
            Ok(())
        }
    }
}

/// The days the archive holds, ascending and never empty.
async fn held(archive: &Archive, request: &Request) -> Result<Vec<ReplayDay>, Failure> {
    let this_year = Day::of_ms(wall_clock_ms()).year();
    let days = archive
        .days(request.market, &request.symbol, this_year)
        .await?;
    if days.is_empty() {
        return Err(Failure::NoHistory(request.symbol.clone()));
    }
    Ok(days)
}

/// Why the archive has no file for `day`, told from the days it does have.
fn missing(symbol: &str, day: String, days: &[ReplayDay]) -> Failure {
    let named = |one: Option<&ReplayDay>| one.map(|one| one.day.clone());
    match (named(days.first()), named(days.last())) {
        (Some(first), _) if day < first => Failure::BeforeMarket {
            symbol: symbol.to_owned(),
            first,
        },
        (_, Some(newest)) if day > newest => Failure::NotYet { day, newest },
        _ => Failure::NoFile(day),
    }
}

/// A file that is removed unless it was moved into place.
struct Scratch(PathBuf);

impl Scratch {
    fn beside(path: &Path, suffix: &str) -> Self {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        Self(PathBuf::from(name))
    }

    fn create(&self) -> io::Result<BufWriter<File>> {
        Ok(BufWriter::new(File::create(&self.0)?))
    }

    /// Flushed to the disk first: a name must never reach an unwritten file.
    fn place(&self, mut file: BufWriter<File>, at: &Path) -> io::Result<()> {
        file.flush()?;
        file.get_ref().sync_all()?;
        drop(file);
        fs::rename(&self.0, at)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// What a killed run left.
fn sweep(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "part") {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn le<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    std::array::from_fn(|i| bytes[at + i])
}

/// Reads the one CSV inside `zip`, inflated as it goes: one local header, then
/// the deflated bytes, whose CRC the header states.
fn csv_of<T>(
    zip: &Path,
    read: impl FnOnce(&mut dyn BufRead) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let broken = |what: &str| Failure::Broken(what.to_owned());
    let mut file = BufReader::new(File::open(zip)?);
    let mut header = [0; 30];
    file.read_exact(&mut header)
        .map_err(|_| broken("it is no zip"))?;
    // The signature, and deflate as the method.
    if header[..4] != *b"PK\x03\x04" || le(&header, 8) != [8, 0] {
        return Err(broken("it is no zip"));
    }
    let name = u16::from_le_bytes(le(&header, 26));
    let extra = u16::from_le_bytes(le(&header, 28));
    file.seek_relative(i64::from(name) + i64::from(extra))?;
    let mut csv = BufReader::new(CrcReader::new(DeflateDecoder::new(file)));
    let value = read(&mut csv)?;
    if csv.get_ref().crc().sum() != u32::from_le_bytes(le(&header, 14)) {
        return Err(broken("it is cut short"));
    }
    Ok(value)
}

fn source(market: BinanceMarket, what: &str) -> String {
    let market = match market {
        BinanceMarket::Spot => "spot",
        BinanceMarket::UsdM => "USD-M perpetual",
    };
    format!("# source=Binance public {what} ({market})\n")
}

fn tape_header(request: &Request, gaps: &[(i64, i64)]) -> String {
    let mut header = format!(
        "# quantick-replay 1\n# symbol={}\n# timezone=UTC\n# side_source=venue_flags\n{}",
        request.symbol,
        source(request.market, "data, aggTrades")
    );
    // The ids of every day are checked, and an empty line says none was missing.
    if gaps.is_empty() {
        header.push_str("# gap=\n");
    }
    for (from, to) in gaps {
        header.push_str(&format!("# gap={from},{to}\n"));
    }
    header.push_str("Date,Time,Price,Volume,Side,Id\n");
    header
}

/// The tape of `zip` written into `scratch`, its header naming any hole.
fn write_tape(
    request: &Request,
    day: Day,
    zip: &Path,
    scratch: &Scratch,
) -> Result<(BufWriter<File>, Option<Scratch>), Failure> {
    let header = tape_header(request, &[]);
    let mut out = scratch.create()?;
    out.write_all(header.as_bytes())?;
    let gaps = csv_of(zip, |csv| {
        convert::trades(csv, &mut out, day, |trades| {
            say(&ReplayAnswer::Progress {
                trades,
                bytes: None,
                total_bytes: None,
            });
        })
    })?;
    if gaps.is_empty() {
        return Ok((out, None));
    }
    // The holes are only known now and the header comes first: copy once.
    out.flush()?;
    let mut rows = File::open(&scratch.0)?;
    rows.seek(io::SeekFrom::Start(header.len() as u64))?;
    let holed = Scratch::beside(&scratch.0, ".gaps.part");
    let mut out = holed.create()?;
    out.write_all(tape_header(request, &gaps).as_bytes())?;
    io::copy(&mut rows, &mut out)?;
    Ok((out, Some(holed)))
}

/// The candles of the `sessions` days before `day`, from the API the chart's
/// history reads, written into `scratch`, and how many days it had. A young
/// market has fewer.
async fn write_context(
    request: &Request,
    day: Day,
    sessions: u32,
    scratch: &Scratch,
) -> Result<(BufWriter<File>, u32), Failure> {
    let klines = BinanceKlineHttp::for_market(request.market);
    let history = fetch_history(
        &klines,
        &request.symbol,
        KLINE_INTERVAL_1M,
        ONE_MINUTE_MS,
        day.before(sessions).start_ms(),
        day.start_ms() - 1,
    )
    .await;
    if !history.complete {
        quiet::may_ask(request.market.rest_base())?;
        return Err(Failure::Candles);
    }
    let mut days: Vec<_> = history
        .bars
        .iter()
        .map(|bar| bar.open_time / DAY_MS)
        .collect();
    days.dedup();
    let served = u32::try_from(days.len()).unwrap_or(sessions);
    let mut out = scratch.create()?;
    write!(
        out,
        "# quantick-context 1\n# symbol={}\n# timezone=UTC\n# interval_ms={ONE_MINUTE_MS}\n\
         # complete={}\n{}Date,Time,Open,High,Low,Close,Volume,Trades\n",
        request.symbol,
        served == sessions,
        source(request.market, "API, 1m klines"),
    )?;
    for bar in history.bars {
        let day = Day::of_ms(bar.open_time);
        writeln!(
            out,
            "{},{},{},{},{},{},{},{}",
            day.text(),
            convert::clock(bar.open_time - day.start_ms()),
            bar.open.normalize(),
            bar.high.normalize(),
            bar.low.normalize(),
            bar.close.normalize(),
            (bar.buy_volume + bar.sell_volume).normalize(),
            bar.trade_count,
        )?;
    }
    Ok((out, served))
}

async fn download(
    archive: &Archive,
    request: &Request,
    day: Day,
    sessions: u32,
) -> Result<(), Failure> {
    let folder = request.out.join(&request.symbol);
    fs::create_dir_all(&folder)?;
    sweep(&folder)?;
    let tape = folder.join(format!("{}.csv", day.text()));
    let zip = Scratch::beside(&tape, ".zip.part");
    let (market, symbol) = (request.market, &request.symbol);
    let progress = |bytes, total_bytes| {
        say(&ReplayAnswer::Progress {
            trades: 0,
            bytes: Some(bytes),
            total_bytes,
        });
    };
    let found = archive
        .fetch(market, symbol, &day.text(), &zip.0, progress)
        .await?;
    if !found {
        let days = held(archive, request).await?;
        return Err(missing(symbol, day.text(), &days));
    }
    let scratch = Scratch::beside(&tape, ".part");
    let (out, holed) = write_tape(request, day, &zip.0, &scratch)?;
    if sessions > 0 {
        let path = folder.join(format!("{}.context.csv", day.text()));
        let candles = Scratch::beside(&path, ".part");
        let written = match write_context(request, day, sessions, &candles).await {
            Ok((context, served)) if served > 0 => candles
                .place(context, &path)
                .map(|()| served)
                .map_err(Failure::from),
            other => other.map(|(_, served)| served),
        };
        // The day is kept without its run-up: its download is not paid twice.
        let served = written.unwrap_or_else(|failure| {
            warn!(?failure, "no candles before the day");
            0
        });
        say(&ReplayAnswer::Context {
            sessions: served,
            complete: served == sessions,
        });
    }
    // Last, because the tape is what makes the day exist.
    holed.as_ref().unwrap_or(&scratch).place(out, &tape)?;
    say(&ReplayAnswer::Done { tape });
    Ok(())
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod replay_tests;
