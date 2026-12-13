use super::*;

#[test]
fn trades_is_refused_for_the_reading_it_lacks_not_as_unknown() {
    let refusal = parse_runnable("trades:2000").unwrap_err();
    assert_eq!(refusal, SpecError::NeedsDealCounter(BarSpec::Trades(2000)));
    let message = refusal.to_string();
    assert!(message.contains("deal counter"), "{message}");
    assert!(message.starts_with("trades:2000"), "{message}");
    assert!(!message.contains("unknown"), "{message}");
}

#[test]
fn every_other_kind_runs_as_the_chart_parses_it() {
    for text in [
        "tick:100",
        "volume:5",
        "dollar:500000",
        "time:1m",
        "imbalance:2500",
        "imbalance:volume:500",
    ] {
        assert_eq!(
            parse_runnable(text),
            Ok(BarSpec::parse(text).unwrap()),
            "{text}"
        );
    }
}

#[test]
fn runnable_boundary_preserves_decimal_scale_and_chart_time_bounds() {
    for (text, summary, config) in [
        ("volume:5.50", "volume(5.50)", "volume:5.50"),
        ("dollar:125.00", "dollar(125.00)", "dollar:125.00"),
    ] {
        let spec = parse_runnable(text).expect(text);
        assert_eq!(spec.summary(), summary, "{text}");
        assert_eq!(spec.to_config_string(), config, "{text}");
    }

    for boundary in ["time:100ms", "time:1d", "time:4w", "time:12mo"] {
        let spec = parse_runnable(boundary).expect(boundary);
        assert_eq!(spec.to_config_string(), boundary, "{boundary}");
    }

    for (text, ms) in [
        ("time:99ms", 99),
        ("time:2419200001ms", 2_419_200_001),
        (
            "time:13mo",
            13 * quantick_engine::time_bucket::CALENDAR_MONTH_MS,
        ),
    ] {
        assert_eq!(
            parse_runnable(text),
            Err(SpecError::Unparsable(BarSpecError::IntervalOutOfRange {
                ms,
                param: text.trim_start_matches("time:").to_owned(),
            })),
            "{text}"
        );
    }
}

#[test]
fn a_nonsense_spec_carries_the_vocabulary_message() {
    let refusal = parse_runnable("candles:5").unwrap_err();
    assert_eq!(
        refusal,
        SpecError::Unparsable(BarSpecError::UnknownKind {
            kind: "candles".to_owned()
        })
    );
    assert!(refusal.to_string().contains("tick"), "{refusal}");
}
