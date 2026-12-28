//! Throwaway probe: a script on a chart whose text input becomes a time.
use super::super::cutoff_script_tests::time_probe_tests::say;
use super::*;

const TEXT: &str = "indicator(\"t\");\nconst from = input.string(\"From\", \"10:00\");\nplot(typeof from === \"string\" ? from.length : -1, \"p\");\n";

fn commit_text(desk: &mut Desk, value: &str) {
    let mut owners = desk.runtime.indicators.registry.script_slots("line.js");
    let target = owners.find(|owner| owner.side == FLOW).expect("running");
    drop(owners);
    let change = Change::Inputs {
        target,
        values: vec![InputValue::Str(value.to_owned())],
        commit: true,
    };
    let edit = apply_settings_change(&desk.runtime, change).expect("a live slot");
    desk.adapter().apply_indicator_edit(edit);
}

#[test]
fn probe_a_text_becomes_a_time_on_a_chart() {
    let mut wrong = Vec::new();
    for (saved, want) in [
        ("09:15", "09:15"),
        ("23:59", "23:59"),
        ("9:15", "12:00"),
        ("noon", "12:00"),
        ("", "12:00"),
    ] {
        let mut desk = desk_running();
        save(&mut desk, TEXT);
        drawn(&mut desk, FLOW);
        commit_text(&mut desk, saved);
        drawn(&mut desk, FLOW);
        let time = TEXT
            .replace("input.string(", "input.time(")
            .replace("10:00", "12:00");
        save(&mut desk, &time);
        let columns = drawn(&mut desk, FLOW);
        let live = view(&mut desk, 0, FLOW).input_values.clone();
        let again = reopened(&mut desk);
        say(&format!(
            "chart {saved:?}: live {live:?}, reopened {again:?}, plot {columns:?}"
        ));
        let expected = [InputValue::Str(want.to_owned())];
        if live != expected || again != expected {
            wrong.push(format!("{saved:?}: {live:?} {again:?}"));
        }
        let shown = view(&mut desk, 0, FLOW);
        let spec = shown.descriptor.inputs[0].clone();
        let read = quantick_control_wire::analysis::input_snapshot(&spec, live.first());
        say(&format!("analysis reads {read:?}"));
        let number = NumericValue::Int(930).validate(&spec);
        say(&format!("the script editor's call, 930: {number:?}"));
        // What a caller past the form would do.
        commit_text(&mut desk, "noon");
        let columns = drawn(&mut desk, FLOW);
        let live = view(&mut desk, 0, FLOW).input_values.clone();
        say(&format!(
            "noon committed past the form: {live:?} {columns:?}, reopened {:?}",
            reopened(&mut desk)
        ));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
