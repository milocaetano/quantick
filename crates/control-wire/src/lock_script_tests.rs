use quantick_control::canonical::validate_control_value;
use serde_json::json;

use super::*;

#[test]
fn an_answer_with_a_meter_passes_the_gateway_check() {
    let watched = WatchedLock {
        row: "row".to_owned(),
        script: "locks/row.js".to_owned(),
        asset: None,
        title: None,
        summary: None,
        meter: meter([-0.0, 2.5]),
        inputs: None,
        inputs_in_force: None,
        file: LockFile::Same,
        not_asked: None,
        counts: false,
        waits_until_next_session: false,
        standing: None,
        held: false,
    };
    let sent = serde_json::to_value(watched).expect("serializes");
    assert_eq!(sent["meter"], json!(["0", "2.5"]));
    validate_control_value(&sent).expect("no floating-point number");
}
