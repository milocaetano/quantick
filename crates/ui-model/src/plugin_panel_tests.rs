use serde_json::json;

use super::*;

#[test]
fn a_press_reaches_no_other_call_and_no_other_plugins_script() {
    let rows = [("r1", "locks/a.js"), ("other", "rival/a.js")]
        .map(|(row, script)| (row.to_owned(), script.to_owned()));
    let call =
        |call: &str, input| press_call("locks", &json!({ "call": call, "input": input }), &rows);
    let editor = SCRIPT_EDITOR_CAPABILITY_ID;
    let open = |action: &str, id: &str| json!({ "operation": { "action": action, "id": id } });
    for (name, input, admitted) in [
        (WATCH.id, json!({ "script": "locks/a.js" }), true),
        (WATCH.id, json!({ "script": "mine.js", "row": "new" }), true),
        (WATCH.id, json!({ "script": "rival/a.js" }), false),
        (
            WATCH.id,
            json!({ "script": "locks/a.js", "row": "other" }),
            false,
        ),
        (COUNT.id, json!({ "row": "r1", "counts": false }), true),
        (COUNT.id, json!({ "row": "other", "counts": false }), false),
        (INPUTS.id, json!({ "row": "nobody", "values": {} }), false),
        (STOP.id, json!({ "row": "other" }), false),
        (editor, open("open", "locks/a.js"), true),
        (editor, open("copy", "rival/a.js"), false),
        (editor, open("save", "locks/a.js"), false),
        (
            editor,
            json!({ "operation": { "action": "replace_source", "source": "" } }),
            false,
        ),
        ("trade.lock.set", json!({}), false),
        (
            "plugin.switch",
            json!({ "plugin": "locks", "on": false }),
            false,
        ),
        ("trade.order.place", json!({}), false),
    ] {
        assert_eq!(
            call(name, input.clone()).is_ok(),
            admitted,
            "{name} {input}"
        );
    }
}

#[test]
fn a_far_off_dashed_line_costs_the_painter_a_bounded_amount() {
    let lines: Vec<_> = (0..50)
        .map(|_| json!(["line", 0, 0, 1e9, 0, "dim", true]))
        .collect();
    let drawing = read(&json!({ "shapes": lines }), 16.0);
    let dashed: f32 = (drawing.prims.iter())
        .filter_map(|prim| match prim {
            ScenePrim::Dashed(ends, ..) => Some((ends[1][0] - ends[0][0]).abs()),
            _ => None,
        })
        .sum();
    assert!(dashed > 0.0 && dashed <= MAX_DASHED, "{dashed}");
}
