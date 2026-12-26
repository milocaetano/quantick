use super::*;
use quantick_engine::bar_registry::definitions::TRADES;

#[test]
fn trades_is_refused_for_the_reading_it_lacks_not_as_unknown() {
    let refusal = parse_configuration("trades:2000").unwrap_err();
    assert_eq!(
        refusal,
        RunnableConfigurationError::NeedsDealCounter(TRADES.of(2000))
    );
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
            parse_configuration(text),
            Ok(BUILTIN_BARS.parse(text).unwrap()),
            "{text}"
        );
    }
}

#[test]
fn runnable_boundary_preserves_decimal_scale_and_chart_time_bounds() {
    for text in [
        "volume:5.50",
        "dollar:125.00",
        "time:100ms",
        "time:1d",
        "time:4w",
        "time:12mo",
    ] {
        let config = parse_configuration(text).expect(text);
        assert_eq!(config.to_config_string(), text, "{text}");
    }

    for text in ["time:99ms", "time:2419200001ms", "time:13mo"] {
        let refusal = parse_configuration(text);
        assert!(
            matches!(refusal, Err(RunnableConfigurationError::Invalid(_))),
            "{text}: {refusal:?}"
        );
    }
}

#[test]
fn a_nonsense_spec_carries_the_vocabulary_message() {
    let refusal = parse_configuration("candles:5").unwrap_err();
    assert!(
        matches!(refusal, RunnableConfigurationError::Invalid(_)),
        "{refusal:?}"
    );
    assert_eq!(
        refusal.to_string(),
        "unknown bar kind 'candles'; one of tick, volume, dollar, time, imbalance, trades, renko"
    );
}
