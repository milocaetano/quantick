//! A recording read back is what passed: prints, book at any instant, holes,
//! and everything whole after a crash.

use quantick_engine::Side;

use super::*;
use crate::Session;
use crate::scratch::ScratchDir;

/// 2026-03-16 12:00:00 UTC.
const NOON: i64 = 1_773_662_400_000;

fn target(scratch: &ScratchDir) -> RecordTarget {
    RecordTarget {
        folder: scratch.path().to_path_buf(),
        provider: "venue".to_owned(),
        symbol: "BTC/USDT".to_owned(),
    }
}

fn trade(at: i64) -> Trade {
    Trade {
        agg_id: 0,
        timestamp_ms: at,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(quantity)).expect("a valid level")
}

fn snapshot(at: i64, id: u64) -> DepthEvent {
    DepthEvent::Snapshot {
        symbol: "BTC/USDT".to_owned(),
        generation: 1,
        observed_at_ms: at,
        effective_at_ms: at,
        price_step: Some(Decimal::ONE),
        snapshot: BookSnapshot::new(
            id,
            vec![level(99, 5)],
            vec![level(101, 5)],
            BookCoverage::Limited {
                levels_per_side: 10,
            },
        ),
    }
}

fn update(at: i64, id: u64) -> DepthEvent {
    let quantity = i64::try_from(id % 7).expect("small");
    // A level per second, so a change left out shows in the book.
    let price = i64::try_from(id % 50).expect("small");
    DepthEvent::Update {
        symbol: "BTC/USDT".to_owned(),
        generation: 1,
        event_time_ms: at,
        delta: BookDelta::new(
            id,
            id,
            vec![level(98 - price, quantity)],
            vec![level(102 + price, quantity)],
        ),
    }
}

/// A print and a book change each second for `seconds` from `from`.
fn record(recorder: &mut Recorder, from: i64, seconds: i64, first_id: u64) -> Vec<DepthEvent> {
    let mut sent = vec![snapshot(from, first_id)];
    recorder.depth(&sent[0]).expect("image written");
    for second in 1..=seconds {
        let id = first_id + second.unsigned_abs();
        let event = update(from + second * 1_000, id);
        recorder
            .trade(&trade(from + second * 1_000))
            .expect("print");
        recorder.depth(&event).expect("change written");
        sent.push(event);
    }
    recorder.flush().expect("flushed");
    sent
}

type Levels = Vec<(Decimal, Decimal)>;

fn levels_of(shadow: &BookShadow) -> (Levels, Levels) {
    let own = |(p, q): (&Decimal, &Decimal)| (*p, *q);
    (
        shadow.book.bids().iter().map(own).collect(),
        shadow.book.asks().iter().map(own).collect(),
    )
}

fn book_at(events: &[DepthEvent], until: i64) -> (Levels, Levels) {
    let mut shadow = BookShadow::default();
    for event in events {
        let at = match event {
            DepthEvent::Snapshot {
                effective_at_ms, ..
            } => *effective_at_ms,
            DepthEvent::Update { event_time_ms, .. } => *event_time_ms,
            DepthEvent::Status { .. } => i64::MIN,
        };
        if at <= until {
            shadow.observe(event);
        }
    }
    levels_of(&shadow)
}

fn drain(player: &mut BookPlayer, until: i64) -> Vec<DepthEvent> {
    let mut out = Vec::new();
    while player.peek(until).is_some() {
        out.extend(player.pop());
    }
    out
}

fn tape_of(recorder: &Recorder) -> PathBuf {
    recorder.status.file.clone().expect("a file was opened")
}

#[test]
fn a_recording_plays_back_the_prints_and_the_book_at_any_instant() {
    let scratch = ScratchDir::new("record-round-trip");
    let mut recorder = Recorder::new(target(&scratch));
    let sent = record(&mut recorder, NOON, 100, 10);
    let tape = tape_of(&recorder);
    assert!(tape.ends_with("venue/BTC_USDT/recorded-20260316.csv"));

    let session = Session::load(&tape, ParseOptions::default()).expect("the tick file loads");
    assert_eq!(session.trades.len(), 100);
    assert_eq!(session.symbol, "BTC/USDT");

    let mut player = BookPlayer::open(&tape, &session.symbol).expect("a book");
    // From the start, then rewound to late instants, which start at an image.
    for (from, until) in [
        (NOON, NOON + 10_000),
        (NOON, NOON + 95_000),
        (NOON + 70_000, NOON + 95_000),
        (NOON + 31_000, NOON + 44_000),
    ] {
        player.start(5, from);
        let events = drain(&mut player, until);
        assert_eq!(book_at(&events, until), book_at(&sent, until), "{from}");
    }
    player.start(5, NOON + 70_000);
    let first = drain(&mut player, NOON + 70_000);
    assert!(matches!(
        first.first(),
        Some(DepthEvent::Snapshot { generation: 5, effective_at_ms, .. })
            if *effective_at_ms >= NOON + 30_000
    ));
}

#[test]
fn a_restart_after_a_crash_keeps_every_whole_part_and_marks_the_hole() {
    let scratch = ScratchDir::new("record-crash");
    let mut recorder = Recorder::new(target(&scratch));
    record(&mut recorder, NOON, 20, 10);
    let tape = tape_of(&recorder);
    drop(recorder);
    // The crash: half a row, and half a frame.
    let append = |path: &Path, bytes: &[u8]| {
        let mut file = OpenOptions::new().append(true).open(path).expect("open");
        file.write_all(bytes).expect("torn tail");
    };
    append(&tape, b"2026-03-16 12:00:2");
    append(&book_path(&tape), b"QBK1\xff\x00\x00\x00torn");

    let read = Session::load(&tape, ParseOptions::default()).expect("opens to the last row");
    assert_eq!(read.trades.len(), 20);
    let mut player = BookPlayer::open(&tape, "BTC/USDT").expect("opens to the last frame");
    player.start(1, NOON);
    assert!(!drain(&mut player, NOON + 20_000).is_empty());

    let mut again = Recorder::new(target(&scratch));
    let sent = record(&mut again, NOON + 60_000, 10, 500);
    let read = Session::load(&tape, ParseOptions::default()).expect("loads");
    assert_eq!(read.trades.len(), 30, "nothing lost by starting again");
    assert_eq!(again.status.holes, 1);
    let gaps: Vec<_> = (read.gaps().iter()).copied().collect();
    assert_eq!(gaps, [(NOON + 20_000, NOON + 61_000)]);

    // The player says the book was lost, then opens a newer capture.
    let mut player = BookPlayer::open(&tape, "BTC/USDT").expect("a book");
    player.start(1, NOON);
    let events = drain(&mut player, NOON + 70_000);
    assert!(events.iter().any(|event| matches!(
        event,
        DepthEvent::Status {
            status: DepthStatus::Resyncing { .. },
            ..
        }
    )));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, DepthEvent::Snapshot { generation: 2, .. }))
    );
    assert_eq!(
        book_at(&events, NOON + 70_000),
        book_at(&sent, NOON + 70_000)
    );
}

#[test]
fn a_second_writer_of_the_same_day_is_refused() {
    let scratch = ScratchDir::new("record-two-writers");
    let mut first = Recorder::new(target(&scratch));
    first.trade(&trade(NOON)).expect("first writes");
    let mut second = Recorder::new(target(&scratch));
    assert!(second.trade(&trade(NOON + 1)).is_err());
    drop(first);
    second.trade(&trade(NOON + 2)).expect("free once closed");
}

#[test]
fn a_day_with_a_book_and_no_print_yet_records_again() {
    let scratch = ScratchDir::new("record-no-print");
    let mut first = Recorder::new(target(&scratch));
    first.depth(&snapshot(NOON, 1)).expect("image");
    first.flush().expect("flushed");
    drop(first);
    let mut again = Recorder::new(target(&scratch));
    again.trade(&trade(NOON + 1_000)).expect("resumes");
    let read = Session::load(&tape_of(&again), ParseOptions::default()).expect("loads");
    assert_eq!(read.trades.len(), 1);
}

#[test]
fn a_book_file_this_build_cannot_read_is_refused_and_left_alone() {
    let scratch = ScratchDir::new("record-foreign-book");
    let mut first = Recorder::new(target(&scratch));
    first.depth(&snapshot(NOON, 1)).expect("image");
    first.flush().expect("flushed");
    let book = book_path(&tape_of(&first));
    drop(first);
    let mut bytes = std::fs::read(&book).expect("book");
    bytes.extend_from_slice(b"QBK9 a later layout");
    std::fs::write(&book, &bytes).expect("written");
    let mut again = Recorder::new(target(&scratch));
    assert!(again.trade(&trade(NOON + 1_000)).is_err());
    assert_eq!(std::fs::read(&book).expect("book"), bytes);
}
