use super::*;
use quantick_indicators::javascript::fake::{FAKE_RUNTIME, closes};
use quantick_indicators::script_runtime::ScriptRuntime;
struct Silent;
impl SessionEffects for Silent {
    fn event(&mut self, _: IndicatorEvent) {}
    fn inputs_rebound(&mut self, _: crate::indicator_session::InputsRebound<'_>) {}
    fn javascript(&self) -> Option<&'static dyn ScriptRuntime> {
        Some(&FAKE_RUNTIME)
    }
}
fn source(default: i64) -> IndicatorSource {
    IndicatorSource::Script {
        name: "defaults.js".into(),
        text: closes("defaults", default),
    }
}
#[test]
fn reload_uses_durable_override_provenance_and_preserves_last_good_on_error() {
    let mut session = IndicatorSession::new();
    let slot = SlotId(0);
    session.add(slot, source(9), &mut Silent);
    session.reload(slot, source(17), Some(vec![]), &mut Silent);
    assert_eq!(session.slots[&slot].values, vec![InputValue::Int(17)]);
    session.reload(
        slot,
        source(23),
        Some(vec![InputValue::Int(4)]),
        &mut Silent,
    );
    assert_eq!(session.slots[&slot].values, vec![InputValue::Int(4)]);
    session.reload(
        slot,
        IndicatorSource::Script {
            name: "defaults.js".into(),
            text: "plot(;".into(),
        },
        Some(vec![]),
        &mut Silent,
    );
    assert_eq!(session.slots[&slot].values, vec![InputValue::Int(4)]);
    assert!(session.slots[&slot].stale.is_some());
    assert_eq!(session.live_instances(), 1);
}
