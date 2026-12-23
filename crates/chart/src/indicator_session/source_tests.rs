use super::*;
use crate::indicator_session::IndicatorEvent;
use quantick_indicators::SourceId;
use quantick_indicators::javascript::fake::{FAKE_RUNTIME, closes};
use quantick_indicators::script_runtime::ScriptRuntime;
struct Silent;
impl SessionEffects for Silent {
    fn event(&mut self, _: IndicatorEvent) {}
    fn inputs_rebound(&mut self, _: InputsRebound<'_>) {}
}
/// Effects over the fake engine, counting the rebinds reported.
#[derive(Default)]
struct Lent(usize);
impl SessionEffects for Lent {
    fn event(&mut self, _: IndicatorEvent) {}
    fn inputs_rebound(&mut self, _: InputsRebound<'_>) {
        self.0 += 1;
    }
    fn javascript(&self) -> Option<&'static dyn ScriptRuntime> {
        Some(&FAKE_RUNTIME)
    }
}
/// A script's saved values go through the one binder (`bind_by_position`,
/// which owns the rules): what fits is kept, the rest takes its default, and
/// a set that did not fit is reported.
#[test]
fn a_scripts_saved_values_bind_cell_by_cell_and_a_misfit_is_reported() {
    let source = IndicatorSource::Script {
        name: "grown.js".to_owned(),
        text: closes("Grown", 20),
    };
    let int = InputValue::Int;
    let rows = [
        (vec![int(50)], int(50), 0),
        (vec![int(50), int(9)], int(50), 1),
        (vec![InputValue::Bool(true)], int(20), 1),
        (vec![], int(20), 0),
    ];
    for (saved, bound, reported) in rows {
        let mut effects = Lent::default();
        let built = source
            .build_with(Some(&saved), &mut effects)
            .expect("the script loads");
        assert_eq!(built.input_values(), vec![bound], "{saved:?}");
        assert_eq!(effects.0, reported, "{saved:?}");
    }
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
/// says so.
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

/// A Pine file names its way out, whatever the text and with an engine lent.
#[test]
fn a_pine_indicator_is_refused_with_the_way_out() {
    for name in ["mine.pine", "MINE.PINE"] {
        let source = IndicatorSource::Script {
            name: name.to_owned(),
            text: closes("Mine", 1),
        };
        let Err(BuildError::Script(message)) = source.build(&mut Lent::default()) else {
            panic!("{name} built");
        };
        assert_eq!(
            message,
            format!("{name}: Pine is no longer supported; convert the script to JavaScript (.js)")
        );
    }
}
