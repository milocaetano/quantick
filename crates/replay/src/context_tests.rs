use super::*;

const SAMPLE: &str = "\
# quantick-context 1
# symbol=WINQ26
# timezone=-03:00
# interval_ms=60000
# complete=true
# source=MetaTrader 5 broker candles
Date,Time,Open,High,Low,Close,Volume,Trades
2026-08-11,09:00:00.000,167500,167600,167450,167580,1234,0
2026-08-11,09:01:00.000,167580,167640,167570,167600,801,0
";

#[test]
fn a_context_file_parses_into_candles() {
    let series = parse_context(SAMPLE).expect("the sample is well formed");
    assert_eq!(series.symbol.as_deref(), Some("WINQ26"));
    assert_eq!(series.timezone.minutes(), -180);
    assert_eq!(series.interval_ms, 60_000);
    assert!(series.complete);
    assert_eq!(series.bars.len(), 2);

    let first = &series.bars[0];
    assert_eq!(first.open, Decimal::from(167_500));
    assert_eq!(first.high, Decimal::from(167_600));
    assert_eq!(first.low, Decimal::from(167_450));
    assert_eq!(first.close, Decimal::from(167_580));
    // The bucket the candle covers, not the stamps of trades inside it.
    assert_eq!(first.close_time, first.open_time + 59_999);
    assert_eq!(series.bars[1].open_time, first.open_time + 60_000);
}

#[test]
fn volume_is_kept_exact_and_delta_reads_as_unmeasured() {
    let series = parse_context(SAMPLE).unwrap();
    let first = &series.bars[0];
    assert_eq!(first.volume(), Decimal::from(1_234), "volume stays exact");
    assert_eq!(
        first.delta(),
        Decimal::ZERO,
        "a broker candle has no aggressor split; zero means not measured"
    );
}

#[test]
fn an_odd_volume_still_adds_back_up() {
    let text = SAMPLE.replace(",1234,0", ",1235,0");
    let series = parse_context(&text).unwrap();
    assert_eq!(series.bars[0].volume(), Decimal::from(1_235));
    assert_eq!(series.bars[0].delta(), Decimal::ZERO);
}

#[test]
fn the_interval_must_be_declared() {
    let text = SAMPLE.replace("# interval_ms=60000\n", "");
    let err = parse_context(&text).expect_err("an undeclared interval is a rejection");
    assert_eq!(err.kind, FormatErrorKind::Interval);
    assert!(!err.advice().is_empty());
}

#[test]
fn a_nonsense_interval_is_named_not_defaulted() {
    for bad in ["# interval_ms=0\n", "# interval_ms=minute\n"] {
        let text = SAMPLE.replace("# interval_ms=60000\n", bad);
        let err = parse_context(&text).expect_err("{bad} must not load");
        assert_eq!(err.kind, FormatErrorKind::Interval);
    }
}

#[test]
fn a_short_download_says_so() {
    let text = SAMPLE.replace("# complete=true", "# complete=false");
    let series = parse_context(&text).unwrap();
    assert!(
        !series.complete,
        "a clipped fetch is carried, not inferred from the bar count"
    );
}

#[test]
fn columns_are_read_by_name_and_extras_ignored() {
    let text = "\
# quantick-context 1
# timezone=+00:00
# interval_ms=60000
Time,Date,Close,Open,Spread,High,Low,Volume
09:00:00.000,2026-08-11,167580,167500,5,167600,167450,1234
";
    let series = parse_context(text).expect("order is free, unknown columns ignored");
    assert_eq!(series.bars.len(), 1);
    assert_eq!(series.bars[0].open, Decimal::from(167_500));
    assert_eq!(series.bars[0].close, Decimal::from(167_580));
    assert_eq!(
        series.bars[0].trade_count, 0,
        "no Trades column: 0 reported"
    );
}

#[test]
fn a_missing_column_names_itself() {
    let text = "\
# interval_ms=60000
Date,Time,Open,High,Low,Volume
2026-08-11,09:00:00.000,1,2,3,4
";
    let err = parse_context(text).expect_err("Close is required");
    assert_eq!(err.kind, FormatErrorKind::MissingColumn);
    assert!(err.to_string().contains("Close"), "{err}");
}

#[test]
fn candles_must_run_forwards() {
    let text = "\
# interval_ms=60000
# timezone=+00:00
Date,Time,Open,High,Low,Close,Volume
2026-08-11,09:01:00.000,1,2,3,4,5
2026-08-11,09:00:00.000,1,2,3,4,5
";
    let err = parse_context(text).expect_err("a replay plays time forward only");
    assert_eq!(err.kind, FormatErrorKind::OutOfOrder);
    assert_eq!(err.line, 5);
}

#[test]
fn a_file_with_no_header_says_which_one_it_wanted() {
    let err = parse_context("# interval_ms=60000\n").expect_err("no columns, no file");
    assert_eq!(err.kind, FormatErrorKind::MissingHeader);
    assert!(err.to_string().contains(CANONICAL_CONTEXT_HEADER), "{err}");
}

#[test]
fn no_candles_is_a_valid_file() {
    let text = "# interval_ms=60000\nDate,Time,Open,High,Low,Close,Volume\n";
    let series = parse_context(text).expect("an empty context is an honest absence");
    assert!(series.bars.is_empty());
}

#[test]
fn a_written_file_reads_back_identical() {
    let series = parse_context(SAMPLE).unwrap();
    let text = write_context(
        &ContextHeader {
            symbol: "WINQ26".to_string(),
            timezone: series.timezone,
            interval_ms: series.interval_ms,
            complete: series.complete,
            source: series.source.clone(),
        },
        &series.bars,
    );
    let round_tripped = parse_context(&text).expect("what we write, we read");
    assert_eq!(round_tripped.bars.len(), series.bars.len());
    for (a, b) in round_tripped.bars.iter().zip(&series.bars) {
        assert_eq!(a, b);
    }
    assert_eq!(round_tripped.interval_ms, series.interval_ms);
    assert_eq!(round_tripped.symbol.as_deref(), Some("WINQ26"));
}

#[test]
fn a_byte_order_mark_does_not_hide_the_first_line() {
    let with_bom = format!("\u{feff}{SAMPLE}");
    let series = parse_context(&with_bom).expect("Windows puts a BOM on everything");
    assert_eq!(series.bars.len(), 2);
    assert_eq!(series.symbol.as_deref(), Some("WINQ26"));
}

#[test]
fn a_context_file_sits_beside_its_session() {
    assert_eq!(
        context_path(Path::new("replay/WINQ26/2026-08-12.csv")),
        PathBuf::from("replay/WINQ26/2026-08-12.context.csv")
    );
    assert_eq!(
        context_path(Path::new("replay/WINQ26-20260812.csv")),
        PathBuf::from("replay/WINQ26-20260812.context.csv")
    );
    assert!(is_context_file(Path::new("a/2026-08-12.context.csv")));
    assert!(!is_context_file(Path::new("a/2026-08-12.csv")));
}
