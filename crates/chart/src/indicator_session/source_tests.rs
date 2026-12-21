use super::*;
use crate::indicator_session::IndicatorEvent;
use quantick_indicators::SourceId;
struct Silent;
impl SessionEffects for Silent {
    fn event(&mut self, _: IndicatorEvent) {}
    fn inputs_rebound(&mut self, _: InputsRebound<'_>) {}
}
/// A script with three inputs, the third of which is imagined to have
/// been added after the trader saved their settings for the first two.
fn grown_script() -> IndicatorSource {
    IndicatorSource::Script {
        name: "grown.pine".to_owned(),
        text: concat!(
            "//@version=5\n",
            "indicator(\"Grown\", overlay=true)\n",
            "len = input.int(20, \"len\")\n",
            "factor = input.float(1.5, \"factor\")\n",
            "added = input.bool(false, \"added\")\n",
            "plot(close)\n"
        )
        .to_owned(),
    }
}
/// Saved indicator settings are stored positionally, so a script that
/// gained an input arrives with fewer saved values than declared inputs.
/// Binding only on an exact count match meant the trader lost the
/// settings for every input that WAS still there — one added knob, and a
/// whole tuned indicator came back at its defaults.
#[test]
fn a_script_that_gained_an_input_keeps_the_values_saved_for_the_older_ones() {
    let saved = vec![InputValue::Int(50), InputValue::Float(2.5)];
    let built = grown_script()
        .build_with(Some(&saved), &mut Silent)
        .expect("the script compiles");
    assert_eq!(
        built.input_values(),
        vec![
            InputValue::Int(50),
            InputValue::Float(2.5),
            InputValue::Bool(false),
        ],
        "the two saved values survive at their own indices and the input added since takes its declared default"
    );
}
/// The type check is what keeps the per-cell bind honest: a value that no
/// longer matches the input at its index is not carried over, it is
/// dropped for that input's default — and its neighbours are unaffected.
///
/// It applies at every count, including a matching one: there is no
/// longer a fast path that hands the vector over unchecked, so a script
/// that changed an input's TYPE without changing how many it has no
/// longer binds the stale value.
#[test]
fn a_saved_value_whose_input_changed_type_falls_back_alone() {
    let saved = vec![
        InputValue::Int(50),
        InputValue::Bool(true), // a float lives at this index now
    ];
    let built = grown_script()
        .build_with(Some(&saved), &mut Silent)
        .expect("the script compiles");
    assert_eq!(
        built.input_values(),
        vec![
            InputValue::Int(50),
            InputValue::Float(1.5),
            InputValue::Bool(false),
        ],
        "the mistyped cell falls back alone; the value before it survives"
    );
}
/// The count-matched case, which used to skip type checks entirely: a
/// script that swapped an input's type while keeping the same number of
/// them bound the stale value straight through.
#[test]
fn a_type_change_at_an_unchanged_count_no_longer_binds_the_stale_value() {
    let saved = vec![
        InputValue::Int(50),
        InputValue::Bool(true), // the float's index
        InputValue::Bool(true),
    ];
    let built = grown_script()
        .build_with(Some(&saved), &mut Silent)
        .expect("the script compiles");
    assert_eq!(
        built.input_values(),
        vec![
            InputValue::Int(50),
            InputValue::Float(1.5),
            InputValue::Bool(true),
        ],
        "three saved, three declared, and the mistyped one still falls back alone"
    );
}
/// An empty value set is a slot that was never given one, not an
/// instruction to forget the values it holds.
///
/// The two readings are indistinguishable at the call site and differ
/// only when a native has been tuned: taking "empty" literally rebuilds
/// it at its declared defaults, which a trader reads as their period
/// resetting itself. The script arm has always made this distinction;
/// this asserts the native arm makes the same one.
#[test]
fn an_empty_value_set_keeps_a_natives_restored_values() {
    let source = IndicatorSource::Native {
        id: "native.ema".to_owned(),
        values: vec![InputValue::Int(21), InputValue::Source(SourceId::Delta)],
    };

    let built = source
        .build_with(Some(&[]), &mut Silent)
        .expect("the EMA is in the catalog");
    assert_eq!(
        built.descriptor().title,
        "EMA(21, delta)",
        "an empty set falls back to what the source carries"
    );

    // And a real set still wins over the carried one.
    let rebound = source
        .build_with(Some(&[InputValue::Int(5)]), &mut Silent)
        .expect("the EMA is in the catalog");
    assert_eq!(rebound.descriptor().title, "EMA(5)");
}

/// Where the shell lends no engine, a `.js` indicator is an error slot that
/// says so, never a Pine compile of JavaScript.
#[test]
fn a_javascript_indicator_without_an_engine_is_an_error_slot_saying_so() {
    let source = IndicatorSource::Script {
        name: "sma.js".to_owned(),
        text: "const meta = { kind: 'indicator', plots: ['sma'] };".to_owned(),
    };
    let Err(BuildError::Script(message)) = source.build(&mut Silent) else {
        panic!("built without an engine");
    };
    assert!(
        message.starts_with("sma.js: JavaScript indicators need"),
        "{message}"
    );
}
