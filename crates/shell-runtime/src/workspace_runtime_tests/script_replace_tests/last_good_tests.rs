//! A chart opened after a restart, when the file of a script on it no longer
//! works: it draws the last version that did, marked stale, and the file is
//! left as it is.

use super::*;

/// [`FIRST`] on [`FLOW_CLOSES`] and on [`CONTEXT_CLOSES`].
const FIRST_ON_FLOW: [f64; 3] = [25.0, 45.0, 65.0];
const FIRST_ON_CONTEXT: [f64; 2] = [1405.0, 1605.0];
const BROKEN: &str = "indicator(\"half done\");\nconst = ;\n";

fn file(desk: &Desk) -> std::path::PathBuf {
    desk.dir.join("indicators").join("line.js")
}

/// Every pane has answered and the app has looked at what they said.
fn settle(desk: &mut Desk) {
    desk.runtime.indicators.last_script_poll = Instant::now();
    for side in [FLOW, CONTEXT] {
        view(desk, 0, side);
    }
    watch(desk);
}

/// Quit and start again: only the saved set and the files outlive it. The
/// scripts load before any history does, as at a real start.
fn restart(desk: &mut Desk) {
    open_again(desk, false);
}

/// Every chart opened again from the saved set and the files alone, the
/// bars there before the scripts when `history_first`.
fn open_again(desk: &mut Desk, history_first: bool) {
    let set = saved_set(desk);
    let tab = desk.runtime.tabs.active_id();
    for side in [FLOW, CONTEXT] {
        (desk.adapter().indicator_layout()).remove_layout_indicators((tab, side));
    }
    desk.runtime.indicators.input_orders = Default::default();
    desk.runtime.indicators.script_library = ScriptLibrary::open(&desk.dir.join("indicators"));
    for side in [FLOW, CONTEXT] {
        let pane = desk.runtime.tabs.runtime_mut(0).pane_mut(side);
        pane.indicator_worker = crate::indicator_worker::spawn();
        let closed = pane.series.state.bars().iter();
        let bars = closed.cloned().map(Into::into).collect();
        let history = IndicatorCommand::Backfilled(bars);
        let mut waits = None;
        if history_first {
            pane.indicator_worker.send(history);
        } else {
            waits = Some(history);
        }
        (desk.adapter().indicator_layout()).materialise((tab, side), &set);
        if let Some(history) = waits {
            let pane = desk.runtime.tabs.runtime_mut(0).pane_mut(side);
            pane.indicator_worker.send(history);
        }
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
    commit_on(&mut desk, FLOW, &[7, 2]);
    assert_eq!(drawn(&mut desk, FLOW), [27.0, 47.0, 67.0]);
    let shown = view(&mut desk, 0, FLOW);
    assert_eq!(shown.descriptor.title, "picky");
    assert_eq!(shown.stale, None);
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
        open_again(&mut desk, true);
        assert_eq!(drawn(&mut desk, FLOW), [29.0, 49.0, 69.0]);
        let shown = view(&mut desk, 0, FLOW);
        assert_eq!(shown.descriptor.title, "first");
        assert!(shown.stale.as_ref().unwrap().contains("too long"));
    }
}
