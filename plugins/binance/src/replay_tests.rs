use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};

use super::*;

fn asked(line: &str) -> Result<Request, Failure> {
    request(line.split(' ').map(str::to_owned))
}

#[test]
fn a_question_names_its_market_by_the_symbol() {
    let download = asked("--symbol btcusdt.p --out d --day 2025-01-01 --context-sessions 5");
    let download = download.expect("a download");
    assert_eq!(download.market, BinanceMarket::UsdM);
    assert_eq!(download.symbol, "BTCUSDT.p");
    assert_eq!(
        download.day,
        Some((Day::parse("2025-01-01").expect("a day"), 5))
    );
    let probe = asked("--symbol BTCUSDT --out d --probe").expect("a probe");
    assert_eq!((probe.market, probe.day), (BinanceMarket::Spot, None));
    for bad in [
        "--symbol ../x --out d --probe",
        "--symbol X --out d",
        "--symbol X --out d --day 2025-02-30",
        "--symbol X --probe",
        "--symbol X --out d --probe --utc-offset-s 0",
    ] {
        assert!(asked(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_missing_day_says_which_kind_of_missing_it_is() {
    let held = ["2020-01-02", "2020-01-04"].map(|day| ReplayDay {
        day: day.to_owned(),
        detail: "trades".to_owned(),
        bytes: None,
    });
    let of = |day: &str| missing("X", day.to_owned(), &held);
    assert!(matches!(of("2020-01-01"), Failure::BeforeMarket { .. }));
    assert!(matches!(of("2020-01-03"), Failure::NoFile(_)));
    assert!(matches!(of("2020-01-05"), Failure::NotYet { .. }));
}

#[test]
fn every_refusal_says_what_it_is_and_what_to_do() {
    let day = || "2025-01-03".to_owned();
    let disk = |kind| Failure::Disk(io::Error::new(kind, "denied"));
    let cases = [
        (
            Failure::Usage("asked badly".to_owned()),
            true,
            "asked badly",
            "Update quantick",
        ),
        (
            Failure::NoHistory("X".to_owned()),
            true,
            "no history for X",
            "Check the symbol",
        ),
        (
            Failure::NotYet {
                day: day(),
                newest: "2025-01-02".to_owned(),
            },
            false,
            "not published 2025-01-03 yet",
            "newest day is 2025-01-02",
        ),
        (
            Failure::BeforeMarket {
                symbol: "X".to_owned(),
                first: day(),
            },
            false,
            "X has no data before 2025-01-03",
            "Pick 2025-01-03",
        ),
        (
            Failure::NoFile(day()),
            false,
            "no file for 2025-01-03",
            "Pick another day",
        ),
        (
            Failure::Silence(Some(30)),
            true,
            "no more requests",
            "Wait 30 s",
        ),
        (
            Failure::Silence(None),
            true,
            "no more requests",
            "in a few minutes",
        ),
        (Failure::Status(503), true, "HTTP 503", "in a few minutes"),
        (
            Failure::Unreachable("timed out".to_owned()),
            true,
            "timed out",
            "internet connection",
        ),
        (
            Failure::Checksum,
            false,
            "does not match",
            "Download the day again",
        ),
        (
            Failure::Broken("line 4".to_owned()),
            false,
            "line 4",
            "Download the day again",
        ),
        (
            disk(io::ErrorKind::StorageFull),
            true,
            "disk is full",
            "Free some space",
        ),
        (
            disk(io::ErrorKind::PermissionDenied),
            true,
            "denied",
            "can be written",
        ),
    ];
    for (failure, all_days, says, advises) in cases {
        let ReplayAnswer::Failed {
            headline,
            fix,
            every_day,
            ..
        } = failure.answer()
        else {
            panic!("{says}: not a failure");
        };
        assert!(headline.contains(says), "{headline}");
        assert!(
            fix.as_deref().is_some_and(|fix| fix.contains(advises)),
            "{says}: {fix:?}"
        );
        assert_eq!(every_day, all_days, "{says}");
    }
}

fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("qbn-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("a folder");
    path
}

/// A zip of one invented file, laid out as the archive's: a local header and
/// the deflated bytes.
fn zipped(path: &Path, csv: &str) {
    let mut crc = Crc::new();
    crc.update(csv.as_bytes());
    let mut zip = b"PK\x03\x04\x14\x00\x00\x00\x08\x00\x00\x00\x00\x00".to_vec();
    zip.extend(crc.sum().to_le_bytes());
    zip.extend([0; 8]);
    zip.extend([5, 0, 0, 0]);
    zip.extend(b"x.csv");
    let mut deflate = DeflateEncoder::new(zip, Compression::default());
    deflate.write_all(csv.as_bytes()).expect("deflated");
    fs::write(path, deflate.finish().expect("finished")).expect("written");
}

#[test]
fn a_hole_is_named_in_the_header_of_the_tape_put_in_place() {
    let folder = folder("holed");
    let (zip, tape) = (folder.join("x.zip"), folder.join("2025-01-01.csv"));
    let ms = 1_735_689_600_000_i64;
    zipped(
        &zip,
        &format!("1,10,1,1,1,{ms},true\n9,11,2,2,2,{},false\n", ms + 5),
    );
    let request = asked("--symbol X --out d --probe").expect("a request");
    let scratch = Scratch::beside(&tape, ".part");
    let day = Day::parse("2025-01-01").expect("a day");
    let (out, holed) = write_tape(&request, day, &zip, &scratch).expect("written");
    assert!(!tape.exists(), "nothing is a day before it is placed");
    holed
        .as_ref()
        .expect("a hole")
        .place(out, &tape)
        .expect("placed");
    drop((scratch, holed));
    let mut text = String::new();
    File::open(&tape)
        .and_then(|mut file| file.read_to_string(&mut text))
        .expect("read");
    assert_eq!(
        text,
        format!(
            "# quantick-replay 1\n# symbol=X\n# timezone=UTC\n# side_source=venue_flags\n\
             # source=Binance public data, aggTrades (spot)\n# gap={ms},{}\n\
             Date,Time,Price,Volume,Side,Id\n\
             2025-01-01,00:00:00.000,10,1,S,1\n2025-01-01,00:00:00.005,11,2,B,9\n",
            ms + 5
        )
    );
    fs::remove_dir_all(folder).expect("removed");
}

#[test]
fn a_cut_zip_is_refused_and_leftovers_are_swept() {
    let folder = folder("cut");
    let zip = folder.join("2025-01-01.csv.zip.part");
    zipped(&zip, "1,10,1,1,1,1735689600000,true\n");
    let whole = fs::read(&zip).expect("read");
    fs::write(&zip, &whole[..whole.len() / 2]).expect("cut");
    let day = Day::parse("2025-01-01").expect("a day");
    let read = csv_of(&zip, |csv| {
        convert::trades(csv, &mut io::sink(), day, |_| {})
    });
    assert!(matches!(read, Err(Failure::Broken(_))));
    fs::write(folder.join("2025-01-01.csv"), "kept").expect("written");
    sweep(&folder).expect("swept");
    let left: Vec<_> = fs::read_dir(&folder)
        .expect("listed")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left, ["2025-01-01.csv"]);
    fs::remove_dir_all(folder).expect("removed");
}
