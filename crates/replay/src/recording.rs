//! A market recording: the day's live prints and order book, kept as they pass.
//!
//! This module alone knows the layout. One UTC day of one market is a pair:
//!
//! ```text
//! <replay folder>/<provider>/<SYMBOL>/recorded-20260316.csv
//! <replay folder>/<provider>/<SYMBOL>/recorded-20260316.book
//! ```
//!
//! The CSV is the ordinary replay tick file, so the library and the backtest
//! read it. The name never collides with a downloaded day. Holes found while
//! recording are `# gap=` lines between the rows, hoisted into the header on
//! load.
//!
//! The book file is a run of frames: `QBK1`, payload length (u32 LE), first
//! event time (i64 LE), a byte saying whether the frame opens on a full image,
//! then a gzip block of text lines (`S` full image, `U` changed levels, `X`
//! book lost). An image is written every [`IMAGE_EVERY_MS`], so a seek never
//! reads from the start. A frame cut short by a crash is ignored, and cut off
//! when recording resumes; so is a CSV row with no line end. A `.lock` file
//! beside the pair keeps a second writer out.
//!
//! Only live prints are recorded: history a feed backfills can be downloaded,
//! and is not what passed. Nothing here reads a clock or starts a thread.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr as _;

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use quantick_engine::Trade;
use quantick_engine::civil::{DAY_MS, civil_from_days};
use quantick_orderbook::{
    ApplyOutcome, BookCoverage, BookDelta, BookLevel, BookSnapshot, DepthEvent, DepthResyncReason,
    DepthStatus, OrderBook,
};
use rust_decimal::Decimal;

use crate::format::{self, ParseOptions, UtcOffset, WriteHeader};

const FILE_PREFIX: &str = "recorded-";
const BOOK_EXTENSION: &str = "book";
const SOURCE_LINE: &str = "# source=recording";
const GAP_PREFIX: &str = "# gap=";
const MAGIC: &[u8; 4] = b"QBK1";
const FRAME_HEADER: usize = 17;
/// A full image of the book is written this often, in market time.
pub const IMAGE_EVERY_MS: i64 = 30_000;
/// A block is closed after this much market time, so a crash loses little.
const BLOCK_MS: i64 = 2_000;
const BLOCK_BYTES: usize = 256 * 1024;
/// How much book before the playhead a replay sends again after a seek.
pub const HISTORY_MS: i64 = 15 * 60 * 1_000;

/// Which market to record, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordTarget {
    pub folder: PathBuf,
    pub provider: String,
    pub symbol: String,
}

/// What `replay.record.set` asks of a tab's port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordAsk {
    Start(RecordTarget),
    Stop,
    Status,
}

/// Where a recording stands. After a stop, the counts of the one just ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordStatus {
    pub recording: bool,
    /// The tick file being written.
    pub file: Option<PathBuf>,
    /// Live prints the feed delivered to the tab since the start.
    pub delivered: u64,
    /// Prints written to disk.
    pub trades: u64,
    /// Book images and changes written.
    pub book_events: u64,
    /// Holes marked.
    pub holes: u64,
    /// Prints older than the one before them, which the file cannot hold.
    pub skipped: u64,
    /// A synchronized book is arriving.
    pub book: bool,
    /// Why writing stopped, when the disk refused.
    pub error: Option<String>,
}

/// The book file beside a recording's tick file.
#[must_use]
pub fn book_path(tape: &Path) -> PathBuf {
    tape.with_extension(BOOK_EXTENSION)
}

/// Whether `tape` was written by recording a live feed, not by a download.
#[must_use]
pub fn is_recording(tape: &Path) -> bool {
    let name = tape.file_name().and_then(|name| name.to_str());
    name.is_some_and(|name| name.starts_with(FILE_PREFIX))
}

/// A tick file's text as the parser takes it: for a recording, without a row a
/// crash cut short, and with the holes marked between rows moved to the header.
#[must_use]
pub fn clean_tape(mut text: String) -> String {
    let head = text.find(format::CANONICAL_HEADER);
    let Some(head) = head.filter(|at| text[..*at].contains(SOURCE_LINE)) else {
        return text;
    };
    text.truncate(text.rfind('\n').map_or(0, |at| at + 1));
    let gaps: String = text[head.min(text.len())..]
        .lines()
        .filter(|line| line.starts_with(GAP_PREFIX))
        .flat_map(|line| [line, "\n"])
        .collect();
    text.insert_str(head, &gaps);
    text
}

/// What one depth event did to the book.
enum Change {
    Image,
    Levels,
    Lost,
    Nothing,
}

/// The book as the events seen so far leave it, so a recording started
/// mid-stream can open on a full image.
#[derive(Debug, Default)]
pub struct BookShadow {
    book: OrderBook,
    symbol: String,
    generation: u64,
    price_step: Option<Decimal>,
    time_ms: i64,
}

impl BookShadow {
    /// Follow one event.
    pub fn observe(&mut self, event: &DepthEvent) {
        let _ = self.apply(event);
    }

    /// Whether a synchronized book is held.
    #[must_use]
    pub fn is_synced(&self) -> bool {
        self.book.is_initialized()
    }

    fn apply(&mut self, event: &DepthEvent) -> Change {
        match event {
            DepthEvent::Snapshot {
                symbol,
                generation,
                effective_at_ms,
                price_step,
                snapshot,
                ..
            } => {
                self.book = OrderBook::default();
                if self.book.install_snapshot(snapshot.clone()).is_err() {
                    return Change::Lost;
                }
                self.symbol.clone_from(symbol);
                self.generation = *generation;
                self.price_step = *price_step;
                self.time_ms = self.time_ms.max(*effective_at_ms);
                Change::Image
            }
            DepthEvent::Update {
                event_time_ms,
                delta,
                ..
            } if self.is_synced() => match self.book.apply_delta(delta) {
                Ok(ApplyOutcome::Applied { .. }) => {
                    self.time_ms = self.time_ms.max(*event_time_ms);
                    Change::Levels
                }
                Ok(ApplyOutcome::Stale { .. }) => Change::Nothing,
                Err(_) => self.lose(),
            },
            DepthEvent::Status {
                status:
                    DepthStatus::Disconnected { .. }
                    | DepthStatus::Resyncing { .. }
                    | DepthStatus::Stopped,
                ..
            } if self.is_synced() => self.lose(),
            _ => Change::Nothing,
        }
    }

    /// The word that this book's source is gone, as a feed would say it.
    #[must_use]
    pub fn lost(&self) -> DepthEvent {
        DepthEvent::Status {
            symbol: self.symbol.clone(),
            generation: self.generation,
            status: DepthStatus::Disconnected {
                error_class: "feed_replaced",
            },
        }
    }

    fn lose(&mut self) -> Change {
        self.book = OrderBook::default();
        Change::Lost
    }

    /// The held book as the snapshot event a fresh consumer would take.
    #[must_use]
    pub fn snapshot(&self) -> Option<DepthEvent> {
        let level = |(price, quantity): (&Decimal, &Decimal)| BookLevel::new(*price, *quantity);
        let bids = self.book.bids().iter().map(level).collect::<Result<_, _>>();
        let asks = self.book.asks().iter().map(level).collect::<Result<_, _>>();
        let snapshot = BookSnapshot::new(
            self.book.last_update_id()?,
            bids.ok()?,
            asks.ok()?,
            self.book.coverage()?,
        );
        Some(DepthEvent::Snapshot {
            symbol: self.symbol.clone(),
            generation: self.generation,
            observed_at_ms: self.time_ms,
            effective_at_ms: self.time_ms,
            price_step: self.price_step,
            snapshot,
        })
    }

    fn image_line(&self) -> Option<String> {
        let coverage = match self.book.coverage()? {
            BookCoverage::Full => "F".to_owned(),
            BookCoverage::Limited { levels_per_side } => format!("L{levels_per_side}"),
            BookCoverage::Window { levels_per_side } => format!("W{levels_per_side}"),
        };
        let step = (self.price_step).map_or_else(|| "-".to_owned(), |step| step.to_string());
        let bids = levels(self.book.bids().iter().map(|(p, q)| (*p, *q)));
        let asks = levels(self.book.asks().iter().map(|(p, q)| (*p, *q)));
        Some(format!(
            "S {} {step} {coverage} {bids} {asks}",
            self.time_ms
        ))
    }
}

fn levels(side: impl Iterator<Item = (Decimal, Decimal)>) -> String {
    let mut out = String::new();
    for (price, quantity) in side {
        let _ = write!(out, "{price}:{quantity},");
    }
    if out.pop().is_none() {
        out.push('-');
    }
    out
}

fn delta_side(side: &[BookLevel]) -> String {
    levels(side.iter().map(|l| (l.price(), l.quantity())))
}

/// The pair of files of one day, open for appending.
struct Day {
    number: i64,
    tape: File,
    tape_path: PathBuf,
    book: File,
    /// Held for as long as this recorder writes the day.
    _lock: File,
    /// Lines of the book frame being built.
    block: String,
    block_first_ms: i64,
    block_has_image: bool,
    last_image_ms: Option<i64>,
}

impl Day {
    fn push(&mut self, time_ms: i64, line: &str) {
        if self.block.is_empty() {
            self.block_first_ms = time_ms;
        }
        self.block.push_str(line);
        self.block.push('\n');
    }

    fn close_block(&mut self) -> io::Result<()> {
        if self.block.is_empty() {
            return Ok(());
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(self.block.as_bytes())?;
        let payload = gz.finish()?;
        let length = u32::try_from(payload.len()).map_err(io::Error::other)?;
        let mut frame = Vec::with_capacity(FRAME_HEADER + payload.len());
        frame.extend_from_slice(MAGIC);
        frame.extend_from_slice(&length.to_le_bytes());
        frame.extend_from_slice(&self.block_first_ms.to_le_bytes());
        frame.push(u8::from(self.block_has_image));
        frame.extend_from_slice(&payload);
        self.book.write_all(&frame)?;
        self.block.clear();
        self.block_has_image = false;
        Ok(())
    }
}

/// Writes one market's recording. The caller owns the thread and the clock.
pub struct Recorder {
    target: RecordTarget,
    day: Option<Day>,
    shadow: BookShadow,
    rows: String,
    last_ms: Option<i64>,
    /// A hole is open since this instant; the next print closes it.
    hole_from: Option<i64>,
    /// Counts; `recording`, `delivered` and `error` are the caller's.
    pub status: RecordStatus,
}

impl Recorder {
    #[must_use]
    pub fn new(target: RecordTarget) -> Self {
        Self {
            target,
            day: None,
            shadow: BookShadow::default(),
            rows: String::new(),
            last_ms: None,
            hole_from: None,
            status: RecordStatus::default(),
        }
    }

    /// Record one live print.
    ///
    /// # Errors
    /// The disk refused.
    pub fn trade(&mut self, trade: &Trade) -> io::Result<()> {
        let time = trade.timestamp_ms;
        self.open_day(time)?;
        if self.last_ms.is_some_and(|last| time < last) {
            self.status.skipped += 1;
            self.hole();
            return Ok(());
        }
        let Some(day) = self.day.as_mut() else {
            return Ok(());
        };
        self.rows.clear();
        if let Some(from) = self.hole_from.take() {
            let _ = writeln!(self.rows, "{GAP_PREFIX}{from},{time}");
            self.status.holes += 1;
        }
        format::write_trade(&mut self.rows, trade, None, UtcOffset::UTC);
        day.tape.write_all(self.rows.as_bytes())?;
        self.last_ms = Some(time);
        self.status.trades += 1;
        Ok(())
    }

    /// Something was missed after the last print recorded.
    pub fn hole(&mut self) {
        self.hole_from = self.hole_from.or(self.last_ms);
    }

    /// Record one depth event.
    ///
    /// # Errors
    /// The disk refused.
    pub fn depth(&mut self, event: &DepthEvent) -> io::Result<()> {
        let change = self.shadow.apply(event);
        let time = self.shadow.time_ms;
        self.status.book = self.shadow.is_synced();
        if matches!(change, Change::Nothing) {
            return Ok(());
        }
        let opened = self.open_day(time)?;
        let Some(day) = self.day.as_mut() else {
            return Ok(());
        };
        if let Change::Lost = change {
            day.push(time, &format!("X {time}"));
            day.last_image_ms = None;
        } else {
            let mut due = (day.last_image_ms).is_none_or(|last| time >= last + IMAGE_EVERY_MS);
            match event {
                DepthEvent::Update { delta, .. } if !opened => {
                    let (bids, asks) = (delta_side(delta.bids()), delta_side(delta.asks()));
                    day.push(time, &format!("U {time} {bids} {asks}"));
                }
                // A new image from the source replaces the book: whoever
                // follows the changes has to drop the one it holds.
                DepthEvent::Snapshot { .. } if day.last_image_ms.is_some() => {
                    day.push(time, &format!("X {time}"));
                    due = true;
                }
                _ => due = true,
            }
            if due && let Some(image) = self.shadow.image_line() {
                day.close_block()?;
                day.push(time, &image);
                day.block_has_image = true;
                day.last_image_ms = Some(time);
            }
        }
        self.status.book_events += 1;
        if time - day.block_first_ms >= BLOCK_MS || day.block.len() >= BLOCK_BYTES {
            day.close_block()?;
        }
        Ok(())
    }

    /// Put what is buffered on disk.
    ///
    /// # Errors
    /// The disk refused.
    pub fn flush(&mut self) -> io::Result<()> {
        match self.day.as_mut() {
            Some(day) => {
                day.close_block()?;
                day.tape.flush()
            }
            None => Ok(()),
        }
    }

    /// Open the files of the UTC day holding `time_ms`, moving forward only;
    /// `true` when they were just opened.
    fn open_day(&mut self, time_ms: i64) -> io::Result<bool> {
        let number = time_ms.div_euclid(DAY_MS);
        if self.day.as_ref().is_some_and(|day| day.number >= number) {
            return Ok(false);
        }
        self.flush()?;
        let (year, month, date) = civil_from_days(number);
        let folder = (self.target.folder)
            .join(folder_name(&self.target.provider))
            .join(folder_name(&self.target.symbol));
        fs::create_dir_all(&folder)?;
        let tape_path = folder.join(format!("{FILE_PREFIX}{year:04}{month:02}{date:02}.csv"));
        let lock = lock_day(&tape_path)?;
        let (tape, recorded_until) = open_tape(&tape_path, &self.target.symbol)?;
        // A day recorded before: what passed in between is a hole.
        if let Some(until) = recorded_until {
            self.last_ms = Some(until);
            self.hole_from = Some(until);
        }
        let (book, had_book) = open_book(&book_path(&tape_path))?;
        let mut day = Day {
            number,
            tape,
            tape_path: tape_path.clone(),
            book,
            _lock: lock,
            block: String::new(),
            block_first_ms: time_ms,
            block_has_image: false,
            last_image_ms: None,
        };
        if had_book {
            day.push(time_ms, &format!("X {time_ms}"));
        }
        self.status.file = Some(day.tape_path.clone());
        self.day = Some(day);
        Ok(true)
    }
}

/// `name` as one folder: a symbol such as `BTC/USDC` or `xyz:NVDA` is not one.
/// The file's `# symbol=` line keeps the true name.
fn folder_name(name: &str) -> String {
    let safe = |c: char| match c {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
        other => other,
    };
    let name: String = name.chars().map(safe).collect();
    if name.chars().all(|c| c == '.') {
        "_".to_owned()
    } else {
        name
    }
}

/// One writer to a day's pair, across tabs and processes; a crash frees it.
fn lock_day(tape: &Path) -> io::Result<File> {
    // Windows locks only a handle opened to read or write, not to append.
    let file = (OpenOptions::new().create(true).read(true).append(true))
        .open(tape.with_extension("lock"))?;
    file.try_lock()
        .map_err(|_| io::Error::other("another recording is writing this market's day"))?;
    Ok(file)
}

/// The tick file, ready to append, and the instant of its last whole row.
fn open_tape(path: &Path, symbol: &str) -> io::Result<(File, Option<i64>)> {
    let old = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let whole = old.rfind('\n').map_or(0, |at| at + 1);
    let header = format::write_header(&WriteHeader {
        symbol: symbol.to_owned(),
        timezone: UtcOffset::UTC,
        side_source: "venue".to_owned(),
        source: Some("recording".to_owned()),
    });
    let kept = &old[..whole];
    // A file that cannot be written on is left as it is and refused: only a
    // header a crash cut short is written again.
    let refuse = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
    let last_ms = if let Some(at) = kept.find(format::CANONICAL_HEADER) {
        let mut rows = kept[at..].lines().skip(1);
        // Depth alone, or a crash before the first print, leaves no rows.
        if rows.all(|line| line.starts_with('#')) {
            None
        } else {
            let parsed = format::parse_file(kept, ParseOptions::default())
                .map_err(|error| refuse(error.to_string()))?;
            parsed.trades.last().map(|trade| trade.timestamp_ms)
        }
    } else if header.starts_with(&old) {
        None
    } else {
        return Err(refuse("this day's tick file is not a recording".to_owned()));
    };
    let mut file = open_to_resume(path)?;
    if kept.contains(format::CANONICAL_HEADER) {
        file.set_len(whole as u64)?;
        file.seek(SeekFrom::End(0))?;
    } else {
        file.set_len(0)?;
        file.write_all(header.as_bytes())?;
    }
    Ok((file, last_ms))
}

/// One complete frame of a book file.
#[derive(Debug, Clone, Copy)]
struct Frame {
    payload_at: u64,
    length: u32,
    first_ms: i64,
    image: bool,
}

/// The complete frames of `file`, and where the last one ends.
fn frames(file: &mut File) -> io::Result<(Vec<Frame>, u64)> {
    let size = file.metadata()?.len();
    let (mut found, mut at) = (Vec::new(), 0_u64);
    let mut head = [0_u8; FRAME_HEADER];
    while at + FRAME_HEADER as u64 <= size {
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut head)?;
        let [
            a,
            b,
            c,
            d,
            l0,
            l1,
            l2,
            l3,
            t0,
            t1,
            t2,
            t3,
            t4,
            t5,
            t6,
            t7,
            image,
        ] = head;
        let length = u32::from_le_bytes([l0, l1, l2, l3]);
        let payload_at = at + FRAME_HEADER as u64;
        if [a, b, c, d] != *MAGIC || payload_at + u64::from(length) > size {
            break;
        }
        found.push(Frame {
            payload_at,
            length,
            first_ms: i64::from_le_bytes([t0, t1, t2, t3, t4, t5, t6, t7]),
            image: image != 0,
        });
        at = payload_at + u64::from(length);
    }
    Ok((found, at))
}

/// The book file, cut back to its last complete frame; `true` when it held any.
fn open_book(path: &Path) -> io::Result<(File, bool)> {
    let mut file = open_to_resume(path)?;
    let (found, end) = frames(&mut file)?;
    // Only what a crash leaves is cut: a frame cut short, or zeros. Anything
    // else is data this build cannot read, and it is left as it is.
    file.seek(SeekFrom::Start(end))?;
    let (mut chunk, mut at, mut torn, mut zeros) = ([0_u8; 4096], 0, true, true);
    loop {
        let read = file.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        for (index, &byte) in chunk.iter().take(read).enumerate() {
            torn &= MAGIC.get(at + index).is_none_or(|&magic| byte == magic);
            zeros &= byte == 0;
        }
        at += read;
    }
    if !torn && !zeros {
        let why = "this day's book file holds what cannot be read";
        return Err(io::Error::new(io::ErrorKind::InvalidData, why));
    }
    file.set_len(end)?;
    file.seek(SeekFrom::End(0))?;
    Ok((file, !found.is_empty()))
}

/// A day file, opened to cut its torn tail and write on. Not in append mode,
/// which on Windows refuses `set_len`; the day's lock keeps writers out.
fn open_to_resume(path: &Path) -> io::Result<File> {
    (OpenOptions::new().create(true).truncate(false))
        .read(true)
        .write(true)
        .open(path)
}

/// One line of a book frame.
enum Line {
    Image {
        time_ms: i64,
        price_step: Option<Decimal>,
        coverage: BookCoverage,
        bids: Vec<BookLevel>,
        asks: Vec<BookLevel>,
    },
    Levels {
        time_ms: i64,
        bids: Vec<BookLevel>,
        asks: Vec<BookLevel>,
    },
    Lost {
        time_ms: i64,
    },
}

impl Line {
    fn time_ms(&self) -> i64 {
        match self {
            Line::Image { time_ms, .. } | Line::Levels { time_ms, .. } | Line::Lost { time_ms } => {
                *time_ms
            }
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let mut words = text.split(' ');
        let kind = words.next()?;
        let time_ms = words.next()?.parse().ok()?;
        let side = |word: Option<&str>| -> Option<Vec<BookLevel>> {
            let word = word?;
            if word == "-" {
                return Some(Vec::new());
            }
            let level = |pair: &str| {
                let (price, quantity) = pair.split_once(':')?;
                let price = Decimal::from_str(price).ok()?;
                BookLevel::new(price, Decimal::from_str(quantity).ok()?).ok()
            };
            word.split(',').map(level).collect()
        };
        match kind {
            "X" => Some(Line::Lost { time_ms }),
            "U" => Some(Line::Levels {
                time_ms,
                bids: side(words.next())?,
                asks: side(words.next())?,
            }),
            "S" => {
                let price_step = Decimal::from_str(words.next()?).ok();
                let coverage = words.next()?;
                let count = || coverage[1..].parse().ok();
                let coverage = match coverage.get(..1)? {
                    "F" => BookCoverage::Full,
                    "L" => BookCoverage::Limited {
                        levels_per_side: count()?,
                    },
                    "W" => BookCoverage::Window {
                        levels_per_side: count()?,
                    },
                    _ => return None,
                };
                Some(Line::Image {
                    time_ms,
                    price_step,
                    coverage,
                    bids: side(words.next())?,
                    asks: side(words.next())?,
                })
            }
            _ => None,
        }
    }
}

/// Reads a recording's book back as the depth events a live source sends.
pub struct BookPlayer {
    file: File,
    frames: Vec<Frame>,
    symbol: String,
    next_frame: usize,
    lines: VecDeque<Line>,
    /// An event built but not yet taken.
    ready: VecDeque<(i64, DepthEvent)>,
    generation: u64,
    update_id: u64,
    needs_image: bool,
}

impl BookPlayer {
    /// The book beside `tape`, if it has one with at least one full image.
    #[must_use]
    pub fn open(tape: &Path, symbol: &str) -> Option<Self> {
        let mut file = File::open(book_path(tape)).ok()?;
        let (frames, _) = frames(&mut file).ok()?;
        frames.iter().any(|frame| frame.image).then(|| Self {
            file,
            frames,
            symbol: symbol.to_owned(),
            next_frame: 0,
            lines: VecDeque::new(),
            ready: VecDeque::new(),
            generation: 0,
            update_id: 0,
            needs_image: true,
        })
    }

    /// Send from the last full image at or before `from_ms`, or the first one,
    /// as capture `generation`.
    pub fn start(&mut self, generation: u64, from_ms: i64) {
        let images = || (self.frames.iter().enumerate()).filter(|(_, frame)| frame.image);
        let before = images().take_while(|(_, frame)| frame.first_ms <= from_ms);
        self.next_frame = before
            .last()
            .or_else(|| images().next())
            .map_or(self.frames.len(), |(index, _)| index);
        self.lines.clear();
        self.ready.clear();
        self.generation = generation;
        self.needs_image = true;
    }

    /// The next event dated at or before `until_ms`, without taking it.
    pub fn peek(&mut self, until_ms: i64) -> Option<&DepthEvent> {
        while self.ready.is_empty() {
            if self.lines.is_empty() && !self.read_frame() {
                return None;
            }
            if self.lines.front()?.time_ms() > until_ms {
                return None;
            }
            let line = self.lines.pop_front()?;
            self.build(line);
        }
        let (time_ms, event) = self.ready.front()?;
        (*time_ms <= until_ms).then_some(event)
    }

    /// Take what [`peek`](Self::peek) showed.
    pub fn pop(&mut self) -> Option<DepthEvent> {
        self.ready.pop_front().map(|(_, event)| event)
    }

    /// Load the next frame's lines; `false` at the end. A damaged frame is a
    /// hole: the book is lost until the next full image.
    fn read_frame(&mut self) -> bool {
        let Some(frame) = self.frames.get(self.next_frame).copied() else {
            return false;
        };
        let mut payload = vec![0; frame.length as usize];
        let mut text = String::new();
        let read = (self.file.seek(SeekFrom::Start(frame.payload_at)))
            .and_then(|_| self.file.read_exact(&mut payload))
            .and_then(|()| GzDecoder::new(payload.as_slice()).read_to_string(&mut text));
        self.next_frame += 1;
        self.lines = match read {
            Ok(_) => text.lines().filter_map(Line::parse).collect(),
            Err(_) => VecDeque::from([Line::Lost {
                time_ms: frame.first_ms,
            }]),
        };
        true
    }

    fn build(&mut self, line: Line) {
        let time_ms = line.time_ms();
        let symbol = self.symbol.clone();
        let generation = self.generation;
        match line {
            Line::Image {
                price_step,
                coverage,
                bids,
                asks,
                ..
            } if self.needs_image => {
                self.needs_image = false;
                self.update_id = 1;
                let synced = DepthStatus::Synchronized {
                    last_update_id: 1,
                    bid_levels: bids.len(),
                    ask_levels: asks.len(),
                };
                let snapshot = DepthEvent::Snapshot {
                    symbol: symbol.clone(),
                    generation,
                    observed_at_ms: time_ms,
                    effective_at_ms: time_ms,
                    price_step,
                    snapshot: BookSnapshot::new(1, bids, asks, coverage),
                };
                let status = DepthEvent::Status {
                    symbol,
                    generation,
                    status: synced,
                };
                self.ready.extend([(time_ms, snapshot), (time_ms, status)]);
            }
            // The book already carries a periodic image.
            Line::Image { .. } => {}
            Line::Levels { bids, asks, .. } if !self.needs_image => {
                self.update_id += 1;
                let id = self.update_id;
                let update = DepthEvent::Update {
                    symbol,
                    generation,
                    event_time_ms: time_ms,
                    delta: BookDelta::new(id, id, bids, asks),
                };
                self.ready.push_back((time_ms, update));
            }
            Line::Lost { .. } if !self.needs_image => {
                self.needs_image = true;
                let reason = DepthResyncReason::SourceRestarted {
                    cause: "recording_hole",
                };
                let status = DepthEvent::Status {
                    symbol,
                    generation,
                    status: DepthStatus::Resyncing { reason },
                };
                // The next image is a new book: only a newer capture takes it.
                self.generation += 1;
                self.ready.push_back((time_ms, status));
            }
            Line::Levels { .. } | Line::Lost { .. } => {}
        }
    }
}

#[cfg(test)]
#[path = "recording_tests.rs"]
mod tests;
