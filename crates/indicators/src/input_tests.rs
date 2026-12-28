/// A fifteenth series would vanish from every settings dropdown without
/// a word: `ALL` is hand-maintained, and the enum's other matches are
/// exhaustive, so nothing else would tell the author. This match is what
/// breaks the build until the array is updated.
#[test]
fn every_source_is_listed_in_all() {
    for source in [
        SourceId::Open,
        SourceId::High,
        SourceId::Low,
        SourceId::Close,
        SourceId::Hl2,
        SourceId::Hlc3,
        SourceId::Ohlc4,
        SourceId::Hlcc4,
        SourceId::Volume,
        SourceId::BuyVolume,
        SourceId::SellVolume,
        SourceId::Delta,
        SourceId::Cvd,
        SourceId::TradeCount,
    ] {
        // The exhaustive match: adding a variant fails to compile here.
        match source {
            SourceId::Open
            | SourceId::High
            | SourceId::Low
            | SourceId::Close
            | SourceId::Hl2
            | SourceId::Hlc3
            | SourceId::Ohlc4
            | SourceId::Hlcc4
            | SourceId::Volume
            | SourceId::BuyVolume
            | SourceId::SellVolume
            | SourceId::Delta
            | SourceId::Cvd
            | SourceId::TradeCount => {}
        }
        assert!(
            SourceId::ALL.contains(&source),
            "{source:?} is missing from SourceId::ALL"
        );
    }
    let mut names: Vec<&str> = SourceId::ALL.iter().map(|s| s.as_str()).collect();
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(before, names.len(), "dialect names must be distinct");
}

use super::*;
use quantick_engine::Bar;
use rust_decimal::Decimal;

fn bar() -> IndicatorBar {
    IndicatorBar::from(&Bar {
        open_time: 0,
        close_time: 1,
        open: Decimal::from(10),
        high: Decimal::from(20),
        low: Decimal::from(5),
        close: Decimal::from(15),
        buy_volume: Decimal::from(3),
        sell_volume: Decimal::from(1),
        trade_count: 4,
    })
}

#[test]
fn every_source_resolves() {
    let b = bar();
    assert_eq!(SourceId::Open.value(&b, 0.0), 10.0);
    assert_eq!(SourceId::High.value(&b, 0.0), 20.0);
    assert_eq!(SourceId::Low.value(&b, 0.0), 5.0);
    assert_eq!(SourceId::Close.value(&b, 0.0), 15.0);
    assert_eq!(SourceId::Hl2.value(&b, 0.0), 12.5);
    assert_eq!(SourceId::Hlc3.value(&b, 0.0), 40.0 / 3.0);
    assert_eq!(SourceId::Ohlc4.value(&b, 0.0), 12.5);
    assert_eq!(SourceId::Hlcc4.value(&b, 0.0), 13.75);
    assert_eq!(SourceId::Volume.value(&b, 0.0), 4.0);
    assert_eq!(SourceId::Delta.value(&b, 0.0), 2.0);
    assert_eq!(SourceId::BuyVolume.value(&b, 0.0), 3.0);
    assert_eq!(SourceId::SellVolume.value(&b, 0.0), 1.0);
    assert_eq!(SourceId::TradeCount.value(&b, 0.0), 4.0);
    assert_eq!(SourceId::Cvd.value(&b, -7.5), -7.5);
}

fn specs() -> Vec<InputSpec> {
    vec![
        InputSpec::Int {
            name: "len".into(),
            title: "Length".into(),
            default: 20,
            min: None,
            max: None,
            step: None,
            options: Vec::new(),
        },
        InputSpec::Float {
            name: "factor".into(),
            title: "Factor".into(),
            default: 1.5,
            min: None,
            max: None,
            step: None,
            options: Vec::new(),
        },
        InputSpec::Bool {
            name: "added".into(),
            title: "Added since".into(),
            default: false,
        },
    ]
}

/// The upgrade case: a script (or a native) gained an input, so the saved
/// set is shorter than the declared one. Refusing the whole set here is
/// how "I reopened the app and every setting was back to default" used to
/// happen — one added knob costing the trader all the others.
#[test]
fn values_saved_before_an_input_existed_still_bind() {
    let saved = vec![Some(InputValue::Int(50)), Some(InputValue::Float(2.5))];
    let bound = bind_by_position(&specs(), &saved);
    assert_eq!(
        bound.values,
        vec![
            InputValue::Int(50),
            InputValue::Float(2.5),
            InputValue::Bool(false),
        ]
    );
    assert_eq!(bound.kept, 2, "both saved cells were taken as they stood");
}

/// An unreadable cell must hold its place. Dropping it from the list
/// instead would slide every later value one input to the left, and
/// same-typed neighbours would take each other's settings in silence.
#[test]
fn an_unreadable_cell_holds_its_place_instead_of_shifting_the_rest() {
    let saved = vec![
        Some(InputValue::Int(50)),
        None,
        Some(InputValue::Bool(true)),
    ];
    let bound = bind_by_position(&specs(), &saved);
    assert_eq!(
        bound.values,
        vec![
            InputValue::Int(50),
            InputValue::Float(1.5),
            InputValue::Bool(true),
        ],
        "the float falls back alone; the bool after it is not pulled forward"
    );
    assert_eq!(bound.kept, 2);
}

/// The type check is the whole guard: a value is a bare number in the
/// file, so an input that changed type would otherwise bind a stale one.
#[test]
fn a_value_whose_input_changed_type_falls_back_alone() {
    let saved = vec![
        Some(InputValue::Int(50)),
        Some(InputValue::Bool(true)),
        Some(InputValue::Bool(true)),
    ];
    let bound = bind_by_position(&specs(), &saved);
    assert_eq!(
        bound.values,
        vec![
            InputValue::Int(50),
            InputValue::Float(1.5),
            InputValue::Bool(true),
        ]
    );
    assert_eq!(bound.kept, 2, "the mistyped cell is not counted as kept");
}

/// A saved tail that no longer has inputs to bind to is ignored, not an
/// error: removing an input is a script edit, not a corrupt file.
#[test]
fn a_saved_set_longer_than_the_declared_one_binds_what_fits() {
    let saved = vec![
        Some(InputValue::Int(50)),
        Some(InputValue::Float(2.5)),
        Some(InputValue::Bool(true)),
        Some(InputValue::Int(9)),
    ];
    let bound = bind_by_position(&specs(), &saved);
    assert_eq!(bound.values.len(), 3);
    assert_eq!(bound.kept, 3);
}

/// A script edit that swaps, adds, removes and retypes inputs: each value
/// stays with its input's name, never with its place.
#[test]
fn a_value_saved_under_a_name_follows_it_through_an_edited_declaration() {
    let saved_as = specs();
    let factor = |name: &str| InputSpec::Float {
        name: name.into(),
        title: name.into(),
        default: 1.5,
        min: None,
        max: None,
        step: None,
        options: Vec::new(),
    };
    let edited = vec![
        InputSpec::Bool {
            name: "added".into(),
            title: "Added since".into(),
            default: false,
        },
        factor("new"),
        // The name of an integer until now.
        factor(saved_as[0].name()),
        factor("factor"),
    ];
    let saved = [
        InputValue::Int(50),
        InputValue::Float(2.5),
        InputValue::Bool(true),
    ];
    let bound = bind_by_name(&saved_as, &saved.map(Some), &edited);
    assert_eq!(
        bound.values,
        [
            InputValue::Bool(true),
            InputValue::Float(1.5),
            InputValue::Float(1.5),
            InputValue::Float(2.5),
        ]
    );
    assert_eq!(bound.kept, 2, "the retyped and the new input take defaults");
    assert!(bind_by_name(&saved_as, &[], &[]).values.is_empty());
}

/// An edit carried to a version with other inputs changes only the inputs both
/// declare as the same type; the rest keep the values that version runs.
#[test]
fn an_edit_carried_by_name_leaves_other_inputs_as_they_run() {
    let int = |name: &str| InputSpec::Int {
        name: name.into(),
        title: name.into(),
        default: 1,
        min: None,
        max: None,
        step: None,
        options: Vec::new(),
    };
    let flag = InputSpec::Bool {
        name: "retyped".into(),
        title: "retyped".into(),
        default: false,
    };
    let from = [int("length"), int("retyped"), int("gone")];
    let to = [int("added"), flag, int("length"), int("late")];
    let edit = [7, 8, 9].map(InputValue::Int);
    let runs = [InputValue::Int(1200), InputValue::Bool(true)].map(Some);
    assert_eq!(
        carry_by_name(&from, &edit, &to, &runs),
        [
            InputValue::Int(1200),
            InputValue::Bool(true),
            InputValue::Int(7),
            InputValue::Int(1),
        ]
    );
}

#[test]
fn defaults_seed_matching_values() {
    let spec = InputSpec::Int {
        name: "len".into(),
        title: "Length".into(),
        default: 9,
        min: Some(1),
        max: None,
        step: None,
        options: Vec::new(),
    };
    assert_eq!(spec.name(), "len");
    assert_eq!(spec.default_value(), InputValue::Int(9));

    let spec = InputSpec::Source {
        name: "src".into(),
        title: "Source".into(),
        default: SourceId::Close,
    };
    assert_eq!(spec.default_value(), InputValue::Source(SourceId::Close));
}

/// A text saved before the script asked for a time of day stays when it is one.
#[test]
fn a_text_binds_to_a_time_of_day_only_as_one_that_compares_in_order() {
    let spec = InputSpec::Time {
        name: "from".into(),
        title: "From".into(),
        default: "12:00".into(),
    };
    for (saved, bound) in [
        ("09:30", "09:30"),
        ("9:30", "12:00"),
        ("+9:30", "12:00"),
        (" 09:30", "12:00"),
        ("25:00", "12:00"),
        ("noon", "12:00"),
    ] {
        let saved_value = Some(InputValue::Str(saved.into()));
        let binding = bind_by_position(std::slice::from_ref(&spec), &[saved_value]);
        assert_eq!(binding.values, [InputValue::Str(bound.into())], "{saved:?}");
        assert_eq!(binding.kept, usize::from(saved == bound), "{saved:?}");
    }
}
