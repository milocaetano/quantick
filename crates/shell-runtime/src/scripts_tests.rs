use quantick_strategy::script_runtime::ScriptLimits;
use serde_json::json;

use super::script_runtime;

#[test]
fn the_shell_runtime_injects_a_working_engine() {
    let limits = ScriptLimits {
        fuel: 100,
        memory_bytes: 1024 * 1024,
    };
    let mut script = script_runtime()
        .load("function onBar(input) { return input.close; }", limits)
        .expect("the source loads");
    assert_eq!(
        script.call("onBar", &json!({ "close": "125430.5" })),
        Ok(json!("125430.5"))
    );
}
