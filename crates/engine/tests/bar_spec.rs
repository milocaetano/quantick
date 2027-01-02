//! The bar vocabulary (`tick:50`, `time:1m`, `imbalance:volume:500`) as the one definition every
//! consumer reads: what parses, what is refused, what a spec writes back, what a zero becomes,
//! and that the builder a spec names cuts each golden into its committed bars.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_engine::bar_registry::{
    BUILTIN_BARS, BarConfiguration, BarConfigurationError,
    definitions::{DOLLAR, IMBALANCE, RENKO, TICK, TIME, VOLUME},
};
use quantick_engine::test_support::dec;
use quantick_engine::{
    Bar, MAX_TIME_INTERVAL_MS, MIN_TIME_INTERVAL_MS, Side, Trade, fixture, fmt_time_interval,
    golden,
};

/// One committed golden per kind, named by the spec string a trader would type for it.
const GOLDENS: [(&str, &str, &str); 5] = [
    (
        "tick:3",
        include_str!("fixtures/tick_trades.csv"),
        include_str!("fixtures/tick_n3_expected.csv"),
    ),
    (
        "volume:5.0",
        include_str!("fixtures/volume_trades.csv"),
        include_str!("fixtures/volume_t5_expected.csv"),
    ),
    (
        "dollar:500",
        include_str!("fixtures/dollar_trades.csv"),
        include_str!("fixtures/dollar_t500_expected.csv"),
    ),
    (
        "time:1s",
        include_str!("fixtures/time_trades.csv"),
        include_str!("fixtures/time_i1000_expected.csv"),
    ),
    (
        "imbalance:8",
        include_str!("fixtures/imbalance_trades.csv"),
        include_str!("fixtures/imbalance_t8_expected.csv"),
    ),
];

fn imbalance(unit: &str, target: u64) -> BarConfiguration {
    IMBALANCE.configure(target.into(), Some(unit)).unwrap()
}

fn cut(spec: BarConfiguration, trades: &[Trade]) -> Vec<Bar> {
    golden::replay(&mut *spec.build(), trades)
}

#[test]
fn the_builder_a_spec_names_cuts_each_golden_exactly() {
    for (text, trades_csv, expected_csv) in GOLDENS {
        let spec = BUILTIN_BARS
            .parse(text)
            .unwrap_or_else(|e| panic!("{text}: {e}"));
        let trades = fixture::parse_trades(trades_csv).expect("trade fixture parses");
        let expected = fixture::parse_bars(expected_csv).expect("expected fixture parses");
        let first = cut(spec, &trades);
        assert_eq!(
            fixture::write_bars(&first),
            fixture::write_bars(&cut(spec, &trades)),
            "{text} cut the same trades two different ways"
        );
        if let Some(report) = golden::diff_bars(&expected, &first) {
            panic!("{text}: {report}");
        }
    }
}

/// A zero from a workspace or config must not pass through: counted kinds floor at one, Decimal
/// kinds at [`DECIMAL_PARAM_FLOOR`](quantick_engine::DECIMAL_PARAM_FLOOR), Renko at its two ticks.
#[test]
fn a_zero_parameter_is_floored_to_a_rule_that_closes_on_something() {
    let floors = [
        ("tick", "1"),
        ("volume", "0.00000001"),
        ("dollar", "0.00000001"),
        ("time", "1"),
        ("imbalance", "1"),
        ("renko", "2"),
    ];
    assert_eq!(BUILTIN_BARS.definitions().len(), floors.len());
    for (id, floor) in floors {
        let kind = BUILTIN_BARS.find(id).unwrap();
        assert_eq!(kind.of(0).parameter(), dec(floor), "{id}");
        assert_eq!(kind.of(377).parameter(), dec("377"), "{id}");
    }
}

/// Whatever a chart shows, a config or workspace can name and get that chart back.
#[test]
fn every_bar_spec_survives_the_config_round_trip() {
    for spec in [
        TICK.of(50),
        RENKO.of(6),
        IMBALANCE.of(100),
        imbalance("volume", 500),
        imbalance("dollar", 2500),
        VOLUME.of(dec("5.25")),
        DOLLAR.of(dec("500000")),
        TIME.of(60_000),
        TIME.of(3_600_000),
        // A parameter with no round unit must fall through to bare milliseconds.
        TIME.of(1_500),
    ] {
        let text = spec.to_config_string();
        assert_eq!(
            BUILTIN_BARS.parse(&text),
            Ok(spec),
            "'{text}' did not come back as the spec that wrote it"
        );
    }
}

/// A saved file naming a removed or never-known kind opens on the tick bar, not on nothing.
#[test]
fn an_unknown_kind_is_replaced_by_the_default_tick_bar_and_nothing_else_is() {
    let mut rule = "trades:5000".to_owned();
    assert!(BUILTIN_BARS.replace_unknown(&mut rule));
    assert_eq!(rule, TICK.default_config().to_config_string());
    for kept in ["time:5m", "imbalance:trades:100", "tick:0", "nonsense"] {
        let mut rule = kept.to_owned();
        assert!(!BUILTIN_BARS.replace_unknown(&mut rule), "{kept}");
        assert_eq!(rule, kept);
    }
}

/// `default_bars`, a workspace and `--bars` speak one vocabulary; padding is tolerated.
#[test]
fn bar_specs_parse_in_the_config_vocabulary() {
    assert_eq!(BUILTIN_BARS.parse("tick:50"), Ok(TICK.of(50)));
    assert_eq!(BUILTIN_BARS.parse("renko:6"), Ok(RENKO.of(6)));
    assert_eq!(
        BUILTIN_BARS.parse("imbalance:100"),
        Ok(IMBALANCE.of(100)),
        "the pre-units short form still names tick imbalance bars"
    );
    assert_eq!(
        BUILTIN_BARS.parse("imbalance:trades:100"),
        Ok(IMBALANCE.of(100))
    );
    assert_eq!(
        BUILTIN_BARS.parse("imbalance:volume:500"),
        Ok(imbalance("volume", 500))
    );
    assert_eq!(
        BUILTIN_BARS.parse("imbalance:dollar:2500"),
        Ok(imbalance("dollar", 2500))
    );
    assert_eq!(BUILTIN_BARS.parse("volume:5"), Ok(VOLUME.of(dec("5"))));
    assert_eq!(BUILTIN_BARS.parse("volume:0.5"), Ok(VOLUME.of(dec("0.5"))));
    assert_eq!(
        BUILTIN_BARS.parse("dollar:500000"),
        Ok(DOLLAR.of(dec("500000")))
    );
    assert_eq!(BUILTIN_BARS.parse("time:1m"), Ok(TIME.of(60_000)));
    assert_eq!(BUILTIN_BARS.parse("time:90s"), Ok(TIME.of(90_000)));
    assert_eq!(BUILTIN_BARS.parse("time:1h"), Ok(TIME.of(3_600_000)));
    assert_eq!(BUILTIN_BARS.parse("time:1500ms"), Ok(TIME.of(1_500)));
    assert_eq!(BUILTIN_BARS.parse("time:60000"), Ok(TIME.of(60_000)));
    assert_eq!(BUILTIN_BARS.parse(" time : 5m "), Ok(TIME.of(300_000)));
}

/// The interval formatter and the parser are inverses over the whole domain.
#[test]
fn time_interval_labels_round_trip_through_the_parser() {
    for ms in [
        MIN_TIME_INTERVAL_MS,
        1_500,
        60_000,
        300_000,
        3_600_000,
        MAX_TIME_INTERVAL_MS,
    ] {
        let label = fmt_time_interval(ms);
        assert_eq!(
            BUILTIN_BARS.parse(&format!("time:{label}")),
            Ok(TIME.of(ms)),
            "{label}"
        );
    }
}

/// A spec no live control could produce must not enter through a config or command line.
#[test]
fn a_spec_no_control_could_produce_does_not_parse() {
    for bad in [
        "",
        "tick",
        "tick:",
        "tick:0",
        "tick:-5",
        "renko:1",
        "volume:0",
        "dollar:nope",
        "imbalance:1.5",
        "imbalance:volume:0",
        "imbalance:volume:1.5",
        "imbalance:notional:500",
        "imbalance:volume:",
        "time:0",
        "time:50ms",
        "time:5w",
        "time:13mo",
        "time:1y",
        "grid:1",
        "candles:5",
    ] {
        let error = BUILTIN_BARS.parse(bad).expect_err(bad);
        assert!(!error.to_string().is_empty(), "{bad} must explain itself");
    }
    // The message gives the vocabulary back, not "invalid input".
    assert!(
        BUILTIN_BARS
            .parse("candles:5")
            .expect_err("rejected")
            .to_string()
            .contains("tick")
    );
}

/// A non-person caller reads why a spec was refused from the variant, not from prose.
#[test]
fn a_refusal_names_its_reason_as_a_variant_and_keeps_its_sentence() {
    const KINDS: &str = "tick, volume, dollar, time, imbalance, renko";
    let cases: [(&str, BarConfigurationError, &str); 8] = [
        (
            "tick",
            BarConfigurationError::NotKindParameter {
                text: "tick".to_owned(),
            },
            "'tick' is not a kind:parameter bar spec, like 'time:1m'",
        ),
        (
            "candles:5",
            BarConfigurationError::UnknownKind {
                kind: "candles".to_owned(),
                known: KINDS.to_owned(),
            },
            "unknown bar kind 'candles'; one of tick, volume, dollar, time, imbalance, renko",
        ),
        (
            "tick:0",
            BarConfigurationError::InvalidCount {
                kind: "tick".to_owned(),
                parameter: "0".to_owned(),
            },
            "tick bars need a positive whole number, got '0'",
        ),
        (
            "dollar:nope",
            BarConfigurationError::InvalidNumber {
                kind: "dollar".to_owned(),
                parameter: "nope".to_owned(),
            },
            "dollar bars need a positive number, got 'nope'",
        ),
        (
            "imbalance:notional:500",
            BarConfigurationError::UnknownChoice {
                choice: "notional".to_owned(),
                known: "trades, volume, dollar".to_owned(),
            },
            "unknown bar parameter choice 'notional'; one of trades, volume, dollar",
        ),
        (
            "imbalance:volume:1.5",
            BarConfigurationError::InvalidCount {
                kind: "imbalance".to_owned(),
                parameter: "1.5".to_owned(),
            },
            "imbalance bars need a positive whole number, got '1.5'",
        ),
        (
            "time:1y",
            BarConfigurationError::InvalidInterval {
                parameter: "1y".to_owned(),
            },
            "'1y' is not a time interval, like '1m' or '30s'",
        ),
        (
            "time:50ms",
            BarConfigurationError::IntervalOutOfRange {
                ms: 50,
                parameter: "50ms".to_owned(),
            },
            "time interval '50ms' is outside 100ms..=4w and is not 1mo..=12mo",
        ),
    ];
    for (text, variant, sentence) in cases {
        let refusal = BUILTIN_BARS.parse(text).expect_err(text);
        assert_eq!(refusal, variant, "{text}");
        assert_eq!(refusal.to_string(), sentence, "{text}");
    }
}

/// The custom-interval drag reads and writes the chips' units: a day is `1d`, not `86400000 ms`.
#[test]
fn the_interval_drag_reads_back_what_it_writes() {
    use quantick_engine::parse_time_interval;
    for ms in [1_500, 90_000, 300_000, 86_400_000, 172_800_000, 604_800_000] {
        let text = fmt_time_interval(ms);
        assert!(!text.contains(' '), "{text}");
        assert_eq!(parse_time_interval(&text), Some(ms), "{text}");
    }
    assert_eq!(fmt_time_interval(86_400_000), "1d");
    assert_eq!(fmt_time_interval(604_800_000), "1w");
    assert_eq!(
        parse_time_interval(" 250 "),
        Some(250),
        "a bare count is ms"
    );
    assert_eq!(parse_time_interval("5 apples"), None);
}

/// The summary speaks the chips' labels, falling to finer units only where no coarser one
/// writes the value back exactly.
#[test]
fn time_summaries_speak_the_chips_language() {
    assert_eq!(fmt_time_interval(60_000), "1m");
    assert_eq!(fmt_time_interval(300_000), "5m");
    assert_eq!(fmt_time_interval(900_000), "15m");
    assert_eq!(fmt_time_interval(3_600_000), "1h");
    assert_eq!(
        fmt_time_interval(90_000),
        "90s",
        "90s is not a round minute"
    );
    assert_eq!(fmt_time_interval(1_000), "1s");
    assert_eq!(fmt_time_interval(1_500), "1500ms");
    assert_eq!(TIME.of(60_000).summary(), "time(1m)");
    assert_eq!(TIME.of(500).summary(), "time(500ms)");
    assert_eq!(TICK.of(100).summary(), "tick(100)");
    assert_eq!(imbalance("volume", 500).summary(), "imbalance(volume 500)");
}

#[test]
fn build_dispatches_every_kind() {
    let trade = Trade {
        agg_id: 1,
        timestamp_ms: 1_100,
        price: dec("100"),
        quantity: dec("1.0"),
        side: Side::Buy,
    };
    // Tick(1) and Imbalance(1) close on the first trade; the others must build and accept one.
    for spec in [
        TICK.of(1),
        VOLUME.of(dec("1.0")),
        DOLLAR.of(dec("100")),
        TIME.of(1),
        IMBALANCE.of(1),
        imbalance("volume", 1),
        imbalance("dollar", 1),
        RENKO.of(2),
    ] {
        let id = spec.id();
        let mut closed = Vec::new();
        spec.build().push_into(&trade, &mut closed);
        if matches!(id, "tick" | "imbalance") {
            assert_eq!(closed.len(), 1, "{id}(1) closes immediately");
        }
    }
}
