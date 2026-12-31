use quantick_plugin_protocol::{PluginTradeSide, PluginTradeWire};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use rust_decimal::Decimal;

use super::{FLUSH_EVERY, KEEP_DAYS, Recorded, TapeGap, TapeJournal, merge};
use crate::time::CivilDate;
use quantick_plugin_protocol::PluginTradeSide::{Buy, Sell, Unknown};

/// A fresh, empty folder for one test, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cedro-tape-journal-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn day(d: u8) -> CivilDate {
    CivilDate::new(2026, 12, d).expect("valid date")
}

fn print(ts: i64, id: Option<&str>, qty: i64, side: PluginTradeSide) -> PluginTradeWire {
    PluginTradeWire {
        timestamp_ms: ts,
        price: Decimal::new(1_234_555, 1),
        quantity: Decimal::from(qty),
        side,
        trade_id: id.map(str::to_string),
        deal_count: Some(2),
    }
}

#[test]
fn a_print_reads_back_exactly_as_written() {
    let scratch = Scratch::new();
    let t0 = Instant::now();
    let mut journal = TapeJournal::open(scratch.0.clone(), t0);
    let written = vec![
        print(1_000, Some("10"), 5, Buy),
        print(1_001, None, 1, Unknown),
        print(1_002, Some("30"), 2, Sell),
    ];
    for p in &written {
        journal.append(day(15), "WINZ26", p, t0).expect("append");
    }
    journal
        .record_gap(
            day(15),
            "WINZ26",
            TapeGap {
                from_ms: 5,
                to_ms: 9,
            },
        )
        .expect("gap");
    drop(journal);

    let mut reopened = TapeJournal::open(scratch.0.clone(), t0);
    let loaded = reopened.load(day(15), "WINZ26").expect("load");
    assert_eq!(
        loaded,
        Recorded {
            prints: written,
            gaps: vec![TapeGap {
                from_ms: 5,
                to_ms: 9
            }],
        }
    );
}

#[test]
fn an_abrupt_close_loses_at_most_the_unflushed_second() {
    let scratch = Scratch::new();
    let t0 = Instant::now();
    let mut journal = TapeJournal::open(scratch.0.clone(), t0);
    journal
        .append(day(15), "WINZ26", &print(1, Some("1"), 1, Buy), t0)
        .expect("append");
    let later = t0 + FLUSH_EVERY;
    journal
        .append(day(15), "WINZ26", &print(2, Some("2"), 1, Buy), later)
        .expect("append");
    journal
        .append(
            day(15),
            "WINZ26",
            &print(3, Some("3"), 1, Buy),
            later + Duration::from_millis(10),
        )
        .expect("append");
    // A crash: nothing runs `Drop`.
    std::mem::forget(journal);

    let mut reopened = TapeJournal::open(scratch.0.clone(), t0);
    let ids: Vec<_> = reopened
        .load(day(15), "WINZ26")
        .expect("load")
        .prints
        .into_iter()
        .map(|p| p.trade_id)
        .collect();
    assert_eq!(ids, [Some("1".to_string()), Some("2".to_string())]);
}

#[test]
fn a_contract_and_a_day_read_only_their_own_file() {
    let scratch = Scratch::new();
    let t0 = Instant::now();
    let mut journal = TapeJournal::open(scratch.0.clone(), t0);
    let rows = [
        ("WINZ26", day(15), "z15"),
        ("WING27", day(15), "g15"),
        ("WINZ26", day(14), "z14"),
    ];
    for (symbol, date, id) in rows {
        journal
            .append(date, symbol, &print(1, Some(id), 1, Buy), t0)
            .expect("append");
    }
    for (symbol, date, id) in rows {
        let ids: Vec<_> = journal
            .load(date, symbol)
            .expect("load")
            .prints
            .into_iter()
            .map(|p| p.trade_id)
            .collect();
        assert_eq!(ids, [Some(id.to_string())], "{symbol} {date:?}");
    }
}

#[test]
fn a_torn_last_line_is_skipped() {
    let scratch = Scratch::new();
    let t0 = Instant::now();
    let mut journal = TapeJournal::open(scratch.0.clone(), t0);
    journal
        .append(day(15), "WINZ26", &print(1, Some("1"), 1, Buy), t0)
        .expect("append");
    drop(journal);
    let path = scratch.0.join("20261215").join("WINZ26.tape");
    let mut text = std::fs::read_to_string(&path).expect("read");
    text.push_str("P;2;12345");
    std::fs::write(&path, text).expect("write");

    let mut reopened = TapeJournal::open(scratch.0.clone(), t0);
    assert_eq!(
        reopened.load(day(15), "WINZ26").expect("load").prints.len(),
        1
    );
}

#[test]
fn opening_keeps_only_the_newest_days() {
    let scratch = Scratch::new();
    let t0 = Instant::now();
    let mut journal = TapeJournal::open(scratch.0.clone(), t0);
    for d in 1..=7 {
        journal
            .append(day(d), "WINZ26", &print(1, Some("1"), 1, Buy), t0)
            .expect("append");
    }
    drop(journal);
    std::fs::create_dir_all(scratch.0.join("notes")).expect("mkdir");

    let _ = TapeJournal::open(scratch.0.clone(), t0);
    let mut left: Vec<_> = std::fs::read_dir(&scratch.0)
        .expect("list")
        .map(|e| e.expect("entry").file_name().into_string().expect("utf8"))
        .collect();
    left.sort();
    let mut expected: Vec<String> = (8 - KEEP_DAYS as u8..=7)
        .map(|d| day(d).to_yyyymmdd())
        .collect();
    expected.push("notes".to_string());
    assert_eq!(left, expected);
}

#[test]
fn merging_keeps_each_print_once_oldest_first() {
    let journal = vec![
        print(1_000, Some("10"), 1, Buy),
        print(1_000, None, 3, Sell),
        print(2_000, Some("20"), 1, Buy),
    ];
    // Newest first, as a descending snapshot would come; overlaps by id and by shape.
    let snapshot = vec![
        print(3_000, Some("30"), 1, Buy),
        print(2_000, Some("20"), 1, Buy),
        print(1_500, None, 4, Sell),
        print(1_000, None, 3, Sell),
        print(500, Some("5"), 1, Buy),
    ];
    let merged = merge(
        Recorded {
            prints: journal,
            gaps: Vec::new(),
        },
        snapshot,
    );
    let shape = |p: &PluginTradeWire| (p.timestamp_ms, p.trade_id.clone(), p.quantity);
    let id = |s: &str| Some(s.to_string());
    assert_eq!(
        merged.trades.iter().map(shape).collect::<Vec<_>>(),
        [
            (500, id("5"), Decimal::from(1)),
            (1_000, id("10"), Decimal::from(1)),
            (1_000, None, Decimal::from(3)),
            (1_500, None, Decimal::from(4)),
            (2_000, id("20"), Decimal::from(1)),
            (3_000, id("30"), Decimal::from(1)),
        ]
    );
    assert_eq!(
        merged.unrecorded.iter().map(shape).collect::<Vec<_>>(),
        [
            (500, id("5"), Decimal::from(1)),
            (1_500, None, Decimal::from(4)),
            (3_000, id("30"), Decimal::from(1)),
        ]
    );
    assert_eq!(
        merged.new_gap, None,
        "the snapshot reaches back into the journal"
    );
}

#[test]
fn a_snapshot_starting_after_the_journal_leaves_a_gap() {
    let rows: [(&str, i64, Option<TapeGap>); 3] = [
        (
            "closed half an hour",
            1_800_000,
            Some(TapeGap {
                from_ms: 1_000,
                to_ms: 1_801_000,
            }),
        ),
        ("just under the mark", 4_999, None),
        (
            "exactly the mark",
            5_000,
            Some(TapeGap {
                from_ms: 1_000,
                to_ms: 6_000,
            }),
        ),
    ];
    for (row, closed_ms, expected) in rows {
        let earlier = TapeGap {
            from_ms: 10,
            to_ms: 20,
        };
        let merged = merge(
            Recorded {
                prints: vec![print(1_000, Some("1"), 1, Buy)],
                gaps: vec![earlier],
            },
            vec![print(1_000 + closed_ms, Some("2"), 1, Buy)],
        );
        assert_eq!(merged.new_gap, expected, "{row}");
        let all: Vec<_> = std::iter::once(earlier).chain(expected).collect();
        assert_eq!(merged.gaps, all, "{row}");
    }
}

#[test]
fn an_empty_side_finds_no_gap() {
    let one = || vec![print(1_000, Some("1"), 1, Buy)];
    let rows = [
        ("first run of the day", Vec::new(), one()),
        ("snapshot empty", one(), Vec::new()),
    ];
    for (row, journal, snapshot) in rows {
        let merged = merge(
            Recorded {
                prints: journal,
                gaps: Vec::new(),
            },
            snapshot,
        );
        assert_eq!(merged.new_gap, None, "{row}");
        assert_eq!(merged.trades.len(), 1, "{row}");
    }
}
