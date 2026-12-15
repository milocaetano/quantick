//! The registration port is exercised without a chart or a legacy enum variant.
use quantick_engine::bar_registry::{BUILTIN_BARS, BarConfiguration, BarRegistry};
use quantick_engine::bar_selection::{
    BarInputAvailability, BarSelection, SelectionCommand, SelectionEffect,
};
use quantick_engine::{BarSpec, fixture, golden};
#[path = "support/seventh_bar.rs"]
mod seventh_bar;

const TAPE: &str = include_str!("fixtures/tick_trades.csv");
const EXPECTED: &str = include_str!("fixtures/tick_n3_expected.csv");

#[test]
fn subfloor_parameter_commands_compare_the_effective_configuration() {
    for id in ["volume", "dollar"] {
        let config = BUILTIN_BARS.find(id).unwrap().default_config();
        let mut selection = BarSelection::new(config);
        let command = SelectionCommand::Parameter {
            name: config.definition().parameter.name,
            value: rust_decimal::Decimal::new(1, 9),
        };
        assert_eq!(
            selection
                .update(command, BarInputAvailability::PRINTS)
                .unwrap(),
            SelectionEffect::Changed
        );
        let effective = selection.spec();
        assert_eq!(effective.parameter(), quantick_engine::DECIMAL_PARAM_FLOOR);
        assert_eq!(
            selection
                .update(command, BarInputAvailability::PRINTS)
                .unwrap(),
            SelectionEffect::Unchanged
        );
        assert_eq!(selection.settle(effective), SelectionEffect::Unchanged);
        let before = selection.clone();
        assert!(
            selection
                .update(
                    SelectionCommand::Parameter {
                        name: config.definition().parameter.name,
                        value: rust_decimal::Decimal::ZERO,
                    },
                    BarInputAvailability::PRINTS
                )
                .is_err()
        );
        assert_eq!(selection, before, "normalization cannot hide invalid input");
    }
}

#[test]
fn subfloor_replace_commands_compare_the_effective_configuration() {
    for id in ["volume", "dollar"] {
        let raw = BUILTIN_BARS.parse(&format!("{id}:0.000000001")).unwrap();
        assert_eq!(
            raw.parameter(),
            rust_decimal::Decimal::new(1, 9),
            "strict parser acceptance and value remain unchanged"
        );
        let mut selection = BarSelection::default();
        let command = SelectionCommand::Replace(raw);
        assert_eq!(
            selection
                .update(command, BarInputAvailability::PRINTS)
                .unwrap(),
            SelectionEffect::Changed
        );
        let effective = selection.spec();
        assert_eq!(effective, raw.clamped());
        assert_eq!(
            selection
                .update(command, BarInputAvailability::PRINTS)
                .unwrap(),
            SelectionEffect::Unchanged
        );
        assert_eq!(selection.settle(effective), SelectionEffect::Unchanged);
        assert_eq!(selection.pending(), None);
    }
}

#[test]
fn registry_factory_cuts_the_committed_tape() {
    let config = BUILTIN_BARS.parse("tick:3").unwrap();
    let bars = golden::replay(&mut *config.build(), &fixture::parse_trades(TAPE).unwrap());
    assert_eq!(
        golden::diff_bars(&fixture::parse_bars(EXPECTED).unwrap(), &bars),
        None
    );
}

#[test]
fn retained_parameters_and_deferred_rebuild_belong_to_the_headless_owner() {
    let mut selection = BarSelection::new(BarSpec::Tick(377));
    let inputs = BarInputAvailability::PRINTS;
    selection
        .update(SelectionCommand::Select("volume"), inputs)
        .unwrap();
    selection
        .update(
            SelectionCommand::Parameter {
                name: "quantity",
                value: rust_decimal::Decimal::new(125, 1),
            },
            inputs,
        )
        .unwrap();
    assert_eq!(
        selection.spec(),
        BarSpec::Volume(rust_decimal::Decimal::new(125, 1))
    );
    selection
        .update(SelectionCommand::Select("tick"), inputs)
        .unwrap();
    assert_eq!(selection.spec(), BarSpec::Tick(377));
    assert_eq!(
        selection.retained("volume"),
        &BarSpec::Volume(rust_decimal::Decimal::new(125, 1))
    );
    let applied = BarConfiguration::from(BarSpec::Tick(50));
    assert_eq!(selection.settle(applied), SelectionEffect::Pending);
    assert_eq!(
        selection.settle(applied),
        SelectionEffect::Rebuild(selection.spec())
    );
    assert_eq!(
        selection.settle(selection.spec()),
        SelectionEffect::Unchanged
    );
}

/// `bars → time` from a tick chart opens on one minute, never one second.
#[test]
fn selecting_time_opens_on_the_default_minute() {
    let mut selection = BarSelection::new(BarSpec::Tick(1));
    let effect = selection.update(SelectionCommand::Select("time"), BarInputAvailability::ALL);
    assert_eq!(effect.unwrap(), SelectionEffect::Changed);
    assert_eq!(selection.spec(), BarSpec::Time(60_000));
}

#[test]
fn unavailable_and_unknown_requests_leave_selection_unchanged() {
    let mut selection = BarSelection::default();
    let original = selection.clone();
    assert!(
        selection
            .update(
                SelectionCommand::Select("trades"),
                BarInputAvailability::PRINTS
            )
            .is_err()
    );
    assert!(
        selection
            .update(
                SelectionCommand::Select("missing"),
                BarInputAvailability::PRINTS
            )
            .is_err()
    );
    assert_eq!(selection, original);
    assert!(BUILTIN_BARS.parse("tick:0").is_err());
    assert!(BUILTIN_BARS.parse("volume:-1").is_err());
    assert!(BUILTIN_BARS.parse("time:99ms").is_err());
    assert!(BUILTIN_BARS.parse("imbalance:unknown:10").is_err());
}

#[test]
fn every_family_member_exposes_the_same_parameter_contract() {
    let expected = [
        ("tick:50", "count", "trades", false, false),
        ("volume:5", "quantity", "base_asset_quantity", true, false),
        (
            "dollar:500000",
            "notional",
            "quote_asset_notional",
            true,
            false,
        ),
        ("time:1m", "interval_ms", "milliseconds", false, false),
        ("imbalance:100", "target", "target_trades", false, false),
        ("trades:2000", "count", "deals", false, true),
        ("renko:50", "ticks", "ticks", false, false),
    ];
    assert_eq!(BUILTIN_BARS.definitions().len(), expected.len());
    for (definition, (text, name, unit, volume, deals)) in
        BUILTIN_BARS.definitions().iter().zip(expected)
    {
        let config = definition.default_config();
        assert_eq!(config.to_config_string(), text);
        assert_eq!(config.definition().parameter.name, name);
        assert_eq!(config.definition().parameter.unit, unit);
        assert_eq!(config.requirements().traded_volume, volume);
        assert_eq!(config.requirements().deal_counter, deals);
        assert_eq!(BUILTIN_BARS.parse(text).unwrap(), config);
        assert!(config.with_parameter("unknown", 3.into()).is_err());
    }
    for unit in ["volume", "dollar"] {
        let config = BUILTIN_BARS
            .parse(&format!("imbalance:{unit}:100"))
            .unwrap();
        assert!(config.requirements().traded_volume);
        assert_eq!(config.choice(), Some(unit));
    }
}

#[test]
fn a_quick_switch_suffix_is_one_letter_kinds_may_share() {
    use quantick_engine::bar_registry::{
        BarConfigurationError, BarDefinition, QuickAlias,
        definitions::{RENKO, TICK, TIME},
    };
    static LETTERED_TIME: BarDefinition = BarDefinition {
        id: "lettered_time",
        quick_alias: Some(QuickAlias {
            suffix: 'x',
            singular: "Time",
            plural: "Times",
        }),
        ..TIME
    };
    static MINUTELY: BarDefinition = BarDefinition {
        id: "minutely",
        quick_alias: Some(QuickAlias {
            suffix: 'm',
            singular: "Minutely",
            plural: "Minutely",
        }),
        ..TICK
    };
    static DIGIT: BarDefinition = BarDefinition {
        id: "digit",
        quick_alias: Some(QuickAlias {
            suffix: '5',
            singular: "Digit",
            plural: "Digits",
        }),
        ..TICK
    };
    static TWIN: BarDefinition = BarDefinition {
        id: "twin",
        quick_alias: Some(QuickAlias {
            suffix: 'r',
            singular: "Twin",
            plural: "Twins",
        }),
        ..TICK
    };
    assert!(matches!(
        BarRegistry::new([&DIGIT]),
        Err(BarConfigurationError::InvalidDefinition { .. })
    ));
    let shared = BarRegistry::new([&RENKO, &TWIN]).unwrap();
    assert_eq!(shared.quick_matches("50r").len(), 2);
    assert!(matches!(
        BarRegistry::new([&LETTERED_TIME]),
        Err(BarConfigurationError::InvalidDefinition { .. })
    ));
    let month_suffix = BarRegistry::new([&TIME, &MINUTELY]).unwrap();
    let month: Vec<_> = month_suffix
        .quick_matches("1mo")
        .into_iter()
        .map(|config| config.to_config_string())
        .collect();
    assert_eq!(month, ["time:1mo"], "`mo` is not the letter `m`");
}

#[test]
fn a_parameter_below_the_declared_minimum_is_refused() {
    use quantick_engine::bar_registry::definitions::RENKO;
    use rust_decimal::Decimal;
    assert!(RENKO.configure(Decimal::ONE, None).is_err());
    assert!(RENKO.configure(Decimal::TWO, None).is_ok());
    let mut selection = BarSelection::new(BUILTIN_BARS.parse("renko:2").unwrap());
    assert_eq!(
        selection.update(
            SelectionCommand::Parameter {
                name: "ticks",
                value: Decimal::ONE,
            },
            BarInputAvailability::PRINTS,
        ),
        Err(
            quantick_engine::bar_selection::SelectionError::Configuration(
                quantick_engine::bar_registry::BarConfigurationError::BelowMinimum {
                    kind: "renko".to_owned(),
                    minimum: "2 ticks".to_owned(),
                }
            )
        )
    );
    assert_eq!(selection.spec().to_config_string(), "renko:2");
}

#[test]
fn duration_parameter_does_not_imply_fixed_time_partition() {
    use quantick_engine::bar_registry::{BarDefinition, definitions::TIME};
    static WINDOW: BarDefinition = BarDefinition {
        id: "window",
        fixed_time_interval: false,
        ..TIME
    };
    let registry = BarRegistry::new([&WINDOW]).unwrap();
    let config = registry.parse("window:1m").unwrap();
    assert_eq!(config.parameter().to_string(), "60000");
    assert_eq!(config.time_interval_ms(), None);
    assert_eq!(
        BUILTIN_BARS.parse("time:1m").unwrap().time_interval_ms(),
        Some(60_000)
    );
}

#[test]
fn legacy_projection_refuses_a_different_definition_reusing_a_legacy_name() {
    use quantick_engine::bar_registry::{BarDefinition, definitions::VOLUME};
    static OTHER: BarDefinition = BarDefinition {
        id: "tick",
        ..VOLUME
    };
    let config = BarRegistry::new([&OTHER])
        .unwrap()
        .parse("tick:0.1")
        .unwrap();
    assert!(BarSpec::try_from(config).is_err());
}

#[test]
fn legacy_restore_keeps_the_exact_positive_floors() {
    use quantick_engine::{DECIMAL_PARAM_FLOOR, ImbalanceUnit};
    use rust_decimal::Decimal;
    for (initial, expected) in [
        (BarSpec::Tick(0), BarSpec::Tick(1)),
        (BarSpec::Trades(0), BarSpec::Trades(1)),
        (BarSpec::Time(0), BarSpec::Time(1)),
        (
            BarSpec::Imbalance(ImbalanceUnit::Trades, 0),
            BarSpec::Imbalance(ImbalanceUnit::Trades, 1),
        ),
        (
            BarSpec::Volume(Decimal::ZERO),
            BarSpec::Volume(DECIMAL_PARAM_FLOOR),
        ),
        (
            BarSpec::Dollar(Decimal::ZERO),
            BarSpec::Dollar(DECIMAL_PARAM_FLOOR),
        ),
    ] {
        assert_eq!(BarSelection::new(initial).spec(), expected);
    }
}

#[test]
fn availability_distinguishes_a_missing_counter_from_a_missing_reading() {
    use quantick_engine::bar_selection::BarUnavailable;
    let selection = BarSelection::default();
    let quoted = BarInputAvailability {
        traded_volume: false,
        deal_counter: false,
        deal_count: false,
    };
    assert_eq!(
        selection.availability("trades", quoted).unwrap(),
        Some(BarUnavailable::DealCounter)
    );
    assert_eq!(
        selection
            .availability(
                "trades",
                BarInputAvailability {
                    deal_counter: true,
                    ..quoted
                }
            )
            .unwrap(),
        Some(BarUnavailable::DealCount)
    );
    assert_eq!(
        selection
            .availability(
                "trades",
                BarInputAvailability {
                    deal_count: true,
                    ..quoted
                }
            )
            .unwrap(),
        None,
        "a loaded day works before hello"
    );
    assert_eq!(
        selection.availability("volume", quoted).unwrap(),
        Some(BarUnavailable::TradedVolume)
    );
    assert_eq!(selection.availability("tick", quoted).unwrap(), None);
}

#[test]
fn retained_imbalance_units_cannot_bypass_volume_availability() {
    let mut selection = BarSelection::new(BarSpec::parse("imbalance:volume:100").unwrap());
    selection
        .update(
            SelectionCommand::Select("tick"),
            BarInputAvailability::PRINTS,
        )
        .unwrap();
    let before = selection.clone();
    let quoted = BarInputAvailability {
        traded_volume: false,
        ..BarInputAvailability::PRINTS
    };
    assert!(
        selection
            .update(SelectionCommand::Select("imbalance"), quoted)
            .is_err()
    );
    assert_eq!(selection, before);
}

#[test]
fn changing_or_reverting_a_pending_selection_never_rebuilds_the_stale_rule() {
    let applied = BarSpec::Tick(50).into();
    let mut selection = BarSelection::new(BarSpec::Tick(100));
    assert_eq!(selection.settle(applied), SelectionEffect::Pending);
    selection
        .update(
            SelectionCommand::Parameter {
                name: "count",
                value: 200.into(),
            },
            BarInputAvailability::PRINTS,
        )
        .unwrap();
    assert_eq!(selection.settle(applied), SelectionEffect::Pending);
    assert_eq!(
        selection.settle(applied),
        SelectionEffect::Rebuild(BarSpec::Tick(200).into())
    );
    selection.set(BarSpec::Tick(100));
    assert_eq!(selection.settle(applied), SelectionEffect::Pending);
    selection.set(applied);
    assert_eq!(selection.settle(applied), SelectionEffect::Unchanged);
    assert_eq!(selection.pending(), None);
}

#[test]
fn a_seventh_definition_uses_the_production_selection_projection_and_factory() {
    // One definition and one registration; no consumer knows its identity.
    let registry = BarRegistry::new(
        BUILTIN_BARS
            .definitions()
            .iter()
            .copied()
            .chain([&seventh_bar::SEVENTH]),
    )
    .unwrap();
    let config = registry.parse("probe:3").unwrap();
    let mut selection = BarSelection::with_registry(registry, config).unwrap();
    selection
        .update(
            SelectionCommand::Select("tick"),
            BarInputAvailability::PRINTS,
        )
        .unwrap();
    selection
        .update(
            SelectionCommand::Select("probe"),
            BarInputAvailability::PRINTS,
        )
        .unwrap();
    assert_eq!(selection.spec().definition().id, "probe");
    assert_eq!(selection.spec().parameter().to_string(), "3");
    assert_eq!(selection.spec().to_config_string(), "probe:3");
    assert!(
        BarSpec::try_from(selection.spec()).is_err(),
        "the legacy enum refuses a new identity honestly"
    );
    let trades = fixture::parse_trades(TAPE).unwrap();
    let bars = golden::replay(&mut *selection.spec().build(), &trades);
    assert_eq!(
        golden::diff_bars(&fixture::parse_bars(EXPECTED).unwrap(), &bars),
        None
    );
}

#[test]
fn a_caption_names_the_kind_and_its_parameter() {
    let caption = |config: &str| BUILTIN_BARS.parse(config).unwrap().caption();
    assert_eq!(caption("renko:6"), "Renko 6");
    assert_eq!(caption("time:1m"), "1m", "a time chart by its interval");
    assert_eq!(caption("tick:50"), "Tick 50");
}

/// The default has to be one of the offered presets, or the pane opens on
/// a value its bars menu lists under Custom… alone.
#[test]
fn the_default_interval_is_one_of_the_named_presets() {
    assert!(
        quantick_engine::bar_registry::TIME_PRESETS
            .iter()
            .any(|(_, ms)| *ms == quantick_engine::DEFAULT_TIME_INTERVAL_MS)
    );
}

/// Every preset the bars menu lists is a value the interval drag beside it
/// accepts, and reads as the spec it sets.
#[test]
fn every_preset_lies_inside_the_shared_interval_domain() {
    for (label, ms) in quantick_engine::bar_registry::TIME_PRESETS {
        assert!(
            quantick_engine::bar_registry::is_time_interval(ms),
            "{label} is outside the interval domain the drag shares"
        );
        assert_eq!(
            quantick_engine::fmt_time_interval(ms),
            label,
            "a preset reads as the spec it sets"
        );
    }
}

/// A typed `1mo` or `3mo` sets the month, never four weeks; a drag past
/// four weeks stops there, and below the shortest interval at it.
#[test]
fn a_typed_month_sets_the_month_and_never_four_weeks() {
    use quantick_engine::time_bucket::admit_interval;
    let (min, max) = (
        quantick_engine::MIN_TIME_INTERVAL_MS,
        quantick_engine::MAX_TIME_INTERVAL_MS,
    );
    for typed in ["1mo", "3mo", "12mo"] {
        let ms = quantick_engine::parse_time_interval(typed).expect("an interval");
        assert_eq!(admit_interval(ms, min, max), ms, "{typed}");
        assert_eq!(quantick_engine::fmt_time_interval(ms), typed);
    }
    assert_eq!(admit_interval(max + 1, min, max), max, "four weeks at most");
    assert_eq!(admit_interval(0, min, max), min);
    let week = quantick_engine::time_bucket::WEEK_MS;
    assert_eq!(admit_interval(week, min, max), week);
}
