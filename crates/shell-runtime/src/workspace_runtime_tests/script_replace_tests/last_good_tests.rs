//! A chart opened after a restart, when the file of a script on it no longer
//! works: it draws the last version that did, marked stale, and the file is
//! left as it is.

use super::*;

#[path = "panel_save_tests.rs"]
mod panel_save_tests;

/// [`FIRST`] on [`FLOW_CLOSES`] and on [`CONTEXT_CLOSES`].
const FIRST_ON_FLOW: [f64; 3] = [25.0, 45.0, 65.0];
const FIRST_ON_CONTEXT: [f64; 2] = [1405.0, 1605.0];
const BROKEN: &str = "indicator(\"half done\");\nconst = ;\n";

fn file(desk: &Desk) -> std::path::PathBuf {
    desk.dir.join("indicators").join("line.js")
}

/// Every pane has answered and the app has looked at what they said.
pub(super) fn settle(desk: &mut Desk) {
    desk.runtime.indicators.last_script_poll = Instant::now();
    for side in [FLOW, CONTEXT] {
        view(desk, 0, side);
    }
    watch(desk);
}

/// Quit, leaving only the saved set and the files, and start with workers that
/// have nothing yet.
fn quit(desk: &mut Desk) -> Vec<SavedIndicator> {
    let set = saved_set(desk);
    let tab = desk.runtime.tabs.active_id();
    desk.runtime.indicators.input_orders = Default::default();
    desk.runtime.indicators.script_library = ScriptLibrary::open(&desk.dir.join("indicators"));
    for side in [FLOW, CONTEXT] {
        (desk.adapter().indicator_layout()).remove_layout_indicators((tab, side));
        let pane = desk.runtime.tabs.runtime_mut(0).pane_mut(side);
        pane.indicator_worker = crate::indicator_worker::spawn();
    }
    set
}

fn show(desk: &mut Desk, side: PaneSide, set: &[SavedIndicator]) {
    let at = (desk.runtime.tabs.active_id(), side);
    desk.adapter().indicator_layout().materialise(at, set);
}

fn history(desk: &mut Desk, side: PaneSide) {
    let pane = desk.runtime.tabs.runtime_mut(0).pane_mut(side);
    let closed = pane.series.state.bars().iter();
    let bars = closed.cloned().map(Into::into).collect();
    (pane.indicator_worker).send(IndicatorCommand::Backfilled(bars));
}

/// Quit and start again: the scripts load before any history does.
fn restart(desk: &mut Desk) {
    let set = quit(desk);
    for side in [FLOW, CONTEXT] {
        show(desk, side, &set);
        history(desk, side);
    }
    settle(desk);
}

/// The first script, run and settled on both panes, its file then `source`.
fn desk_left_with(source: &[u8]) -> Desk {
    let mut desk = desk_running();
    settle(&mut desk);
    std::fs::write(file(&desk), source).unwrap();
    desk
}

#[test]
fn a_broken_file_draws_the_last_good_version_after_a_restart_until_it_is_mended() {
    let rows: [(&str, &[u8], &str); 3] = [
        ("does not load", BROKEN.as_bytes(), "JS_SYNTAX line 2"),
        (
            "throws over the bars",
            b"indicator(\"t\");\nif (close[0] > 0) throw new Error('later');\n",
            "later",
        ),
        ("is not text", &[0xff, 0xfe, 0x00], "UTF-8"),
    ];
    for (case, broken, reason) in rows {
        let mut desk = desk_left_with(broken);
        for _ in 0..2 {
            restart(&mut desk);
            assert_eq!(drawn(&mut desk, FLOW), FIRST_ON_FLOW, "{case}");
            assert_eq!(drawn(&mut desk, CONTEXT), FIRST_ON_CONTEXT, "{case}");
            let shown = view(&mut desk, 0, FLOW);
            let stale = shown.stale.clone().unwrap_or_default();
            assert!(stale.contains(reason), "{case}: {stale:?}");
            assert_eq!(std::fs::read(file(&desk)).unwrap(), broken, "{case}");
        }

        let mended = FIRST.replace("first", "mended");
        write_outside(&file(&desk), &mended);
        settle(&mut desk);
        assert_eq!(drawn(&mut desk, FLOW), FIRST_ON_FLOW, "{case}");
        let shown = view(&mut desk, 0, FLOW);
        assert_eq!(shown.descriptor.title, "mended", "{case}");
        assert_eq!(shown.stale, None, "{case}");
    }
}

/// A version that fails on one chart only: after a restart that chart draws
/// the one before it, as it did until then, and the other the new one. The
/// saved values are the new version's, which has them in another order.
#[test]
fn a_version_that_fails_on_one_chart_keeps_the_older_one_for_it() {
    let mut desk = desk_running();
    commit_on(&mut desk, FLOW, &[9, 3]);
    settle(&mut desk);
    let (flow, context) = ([1039.0, 1069.0, 1099.0], [2109.0, 2409.0]);
    save(&mut desk, THROWS_ON_CONTEXT);
    settle(&mut desk);
    for restarts in 0..2 {
        assert_eq!(drawn(&mut desk, FLOW), flow, "{restarts} restarts");
        assert_eq!(view(&mut desk, 0, FLOW).stale, None);
        assert_eq!(drawn(&mut desk, CONTEXT), context, "{restarts} restarts");
        let stale = view(&mut desk, 0, CONTEXT).stale.clone();
        assert!(stale.is_some_and(|stale| stale.contains("line 5")));
        restart(&mut desk);
    }

    // Set on the chart drawing the older version, by its own form.
    commit_on(&mut desk, CONTEXT, &[8, 3]);
    assert_eq!(drawn(&mut desk, FLOW), flow.map(|value| value - 1.0));
    save(&mut desk, REORDERED);
    assert_eq!(drawn(&mut desk, CONTEXT), [3108.0, 3408.0]);
    assert_eq!(view(&mut desk, 0, CONTEXT).stale, None);
}

/// The file fails with the saved input values and runs with others.
#[test]
fn inputs_the_file_runs_with_bring_it_back() {
    let picky = "indicator(\"picky\");
const length = input.int(\"Length\", 0);
const scale = input.int(\"Scale\", 2);
if (length < 1 && close[0] > 0) throw new Error('too short');
plot(close[0] * scale + length, \"p\");
";
    let mut desk = desk_left_with(picky.as_bytes());
    restart(&mut desk);
    assert_eq!(view(&mut desk, 0, FLOW).descriptor.title, "first");
    assert!(view(&mut desk, 0, FLOW).stale.is_some());
    // Tried in the settings form, then put back: only the last is kept.
    for (length, title) in [(7, "picky"), (0, "first"), (3, "picky")] {
        try_on_flow(&mut desk, &[length, 2]);
        let expected = [20, 40, 60].map(|twice| (twice + length) as f64);
        assert_eq!(drawn(&mut desk, FLOW), expected);
        let shown = view(&mut desk, 0, FLOW);
        assert_eq!(shown.descriptor.title, title);
        assert_eq!(shown.stale.is_some(), title == "first");
        settle(&mut desk);
    }
    // The other chart still draws the older one, so it is the one kept.
    restart(&mut desk);
    assert_eq!(view(&mut desk, 0, FLOW).descriptor.title, "first");
}

/// The settings form shows `values` on the flow chart, nothing applied yet.
fn try_on_flow(desk: &mut Desk, values: &[i64]) {
    let mut owners = desk.runtime.indicators.registry.script_slots("line.js");
    let target = owners.find(|owner| owner.side == FLOW).expect("running");
    drop(owners);
    let change = Change::Inputs {
        target,
        values: values.iter().copied().map(InputValue::Int).collect(),
        commit: false,
    };
    assert!(apply_settings_change(&desk.runtime, change).is_none());
}

/// Opened again over history already there, as when the layout changes: a file
/// that runs with its own defaults and fails with the trader's values gives
/// way, and the version it gave way to is still the one kept.
#[test]
fn a_file_that_fails_with_the_saved_inputs_gives_way_on_a_running_chart() {
    let picky = FIRST.replace("first", "picky")
        + "if (length > 8 && close[0] > 0) throw new Error('too long');\n";
    let mut desk = desk_running();
    commit_on(&mut desk, FLOW, &[9, 2]);
    settle(&mut desk);
    std::fs::write(file(&desk), &picky).unwrap();
    for _ in 0..2 {
        let set = quit(&mut desk);
        for side in [FLOW, CONTEXT] {
            history(&mut desk, side);
            show(&mut desk, side, &set);
        }
        settle(&mut desk);
        assert_eq!(drawn(&mut desk, FLOW), [29.0, 49.0, 69.0]);
        let shown = view(&mut desk, 0, FLOW);
        assert_eq!(shown.descriptor.title, "first");
        assert!(shown.stale.as_ref().unwrap().contains("too long"));
    }
}

/// One chart answers, and the app keeps what it ran, before the other has its
/// history: the version the later chart needs is still there next time.
#[test]
fn a_chart_that_answers_late_still_finds_its_version_next_time() {
    let mut desk = desk_left_with(THROWS_ON_CONTEXT.as_bytes());
    let kept = desk.dir.join("indicators/last-good/line.js");
    for _ in 0..2 {
        let set = quit(&mut desk);
        for side in [FLOW, CONTEXT] {
            show(&mut desk, side, &set);
        }
        history(&mut desk, FLOW);
        settle(&mut desk);
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), THROWS_ON_CONTEXT);
        history(&mut desk, CONTEXT);
        settle(&mut desk);
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), FIRST);
        assert_eq!(drawn(&mut desk, CONTEXT), FIRST_ON_CONTEXT);
        assert!(view(&mut desk, 0, CONTEXT).stale.is_some());
    }
}

/// An indicator that became a strategy: once that ran, whatever happens to the
/// file, the indicator it was never comes back.
#[test]
fn a_script_that_became_a_strategy_never_goes_back() {
    let strategy = "const kind = strategy;\nkind(\"mine\");\nplot(close[0], \"p\");\n";
    let mut desk = desk_left_with(strategy.as_bytes());
    restart(&mut desk);
    assert_eq!(drawn(&mut desk, FLOW), [10.0, 20.0, 30.0]);
    let kept = desk.dir.join("indicators/last-good/line.js");
    assert!(!kept.exists());
    std::fs::write(file(&desk), [0xff, 0xfe, 0x00]).unwrap();
    restart(&mut desk);
    let shown = view(&mut desk, 0, FLOW);
    assert!(shown.error.is_some() && shown.stale.is_none());
}

/// A value the older version fails with, tried in the form and put back: the
/// line comes back with the values it had.
#[test]
fn a_value_that_stops_the_older_version_can_be_undone() {
    let mut desk = desk_running();
    let picky = FIRST.replace("first", "picky")
        + "if (length > 8 && close[0] > 0) throw new Error('no');\n";
    save(&mut desk, &picky);
    commit_on(&mut desk, FLOW, &[7, 2]);
    settle(&mut desk);
    std::fs::write(file(&desk), BROKEN).unwrap();
    restart(&mut desk);
    try_on_flow(&mut desk, &[9, 2]);
    assert!(view(&mut desk, 0, FLOW).error.is_some());
    try_on_flow(&mut desk, &[7, 2]);
    assert_eq!(drawn(&mut desk, FLOW), [27.0, 47.0, 67.0]);
    assert!(view(&mut desk, 0, FLOW).stale.is_some());
}
