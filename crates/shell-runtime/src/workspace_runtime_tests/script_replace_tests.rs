//! A replaced library script on the real engine and the real workers: every
//! pane running it redraws the new version in its own slot, and a version
//! that throws on one pane leaves that pane drawing the old one.

use quantick_chart::indicator_session::IndicatorCommand;
use quantick_chart::indicator_views::IndicatorView;
use quantick_indicators::InputValue;
use quantick_stores::script_library::ScriptLibrary;
use quantick_ui_model::indicator_layout::IndicatorEdit;

use super::*;
use crate::indicator_ops::write_library_script;

/// `Length` 5 and `Scale` 2 over the close.
const FIRST: &str = "indicator(\"first\");
const length = input.int(\"Length\", 5);
const scale = input.int(\"Scale\", 2);
plot(close[0] * scale + length, \"p\");
";

/// The two inputs swapped, one added between them, another formula.
const REORDERED: &str = "indicator(\"reordered\");
const scale = input.int(\"Scale\", 2);
const shift = input.int(\"Shift\", 1000);
const length = input.int(\"Length\", 5);
plot(close[0] * scale + length + shift, \"p\");
";

const FLOW: PaneSide = PaneSide::Flow;
const CONTEXT: PaneSide = PaneSide::Time(0);
/// The closes each pane's history holds.
const FLOW_CLOSES: [i64; 3] = [10, 20, 30];
const CONTEXT_CLOSES: [i64; 2] = [700, 800];

/// `prints` trades per close, a minute between closes; one more print opens
/// the bar after them, so every close is a closed bar on either chart.
fn tape(closes: &[i64], prints: u64) -> Vec<quantick_engine::Trade> {
    let opening = closes.last().map(|close| (close, 1));
    let closing = closes.iter().map(|close| (close, prints));
    let rows = closing.chain(opening).enumerate();
    let prices = rows.flat_map(|(bar, (close, prints))| (0..prints).map(move |_| (bar, *close)));
    (prices.enumerate())
        .map(|(index, (bar, close))| quantick_engine::Trade {
            agg_id: index as u64,
            timestamp_ms: 60_000 * (bar as i64 + 1) + index as i64,
            price: rust_decimal::Decimal::from(close),
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        })
        .collect()
}

/// `line.js` holding [`FIRST`], added to the flow pane of the active tab as
/// the picker adds it, so every pane on that layout runs it.
fn desk_running() -> Desk {
    let mut desk = Desk::new();
    let library = desk.dir.join("indicators");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join("line.js"), FIRST).unwrap();
    desk.runtime.indicators.script_library = ScriptLibrary::open(&library);
    desk.adapter().maintain_layouts();
    fill(&mut desk, 0);
    let index = (desk.runtime.indicators.script_library)
        .index_of("line.js")
        .unwrap();
    let edit = crate::indicator_ops::add_library_script_at(&mut desk.runtime, index);
    desk.adapter().apply_indicator_edit(edit.expect("attached"));
    desk
}

/// Real workers and closed history on tab `at`'s flow and first context pane.
fn fill(desk: &mut Desk, at: usize) {
    for (side, closes, prints) in [(FLOW, &FLOW_CLOSES[..], 50), (CONTEXT, &CONTEXT_CLOSES, 1)] {
        let pane = desk.runtime.tabs.runtime_mut(at).pane_mut(side);
        pane.indicator_worker = crate::indicator_worker::spawn();
        for trade in tape(closes, prints) {
            pane.series.state.ingest_live(&trade);
        }
        let closed = pane.series.state.bars().iter();
        let bars: Vec<_> = closed.cloned().map(Into::into).collect();
        assert_eq!(bars.len(), closes.len(), "{side:?}");
        (pane.indicator_worker).send(IndicatorCommand::Backfilled(bars));
    }
}

/// The one view on tab `at`'s `side` once its worker has settled.
fn view(desk: &mut Desk, at: usize, side: PaneSide) -> &mut IndicatorView {
    let pane = desk.runtime.tabs.runtime_mut(at).pane_mut(side);
    pane.indicator_worker.flush();
    pane.apply_indicator_events();
    let slots: Vec<_> = (pane.indicators.all().iter())
        .map(|view| view.slot)
        .collect();
    assert_eq!(slots.len(), 1, "{side:?}: one slot, never a second");
    pane.indicators.view_mut(slots[0]).unwrap()
}

/// What tab 0's `side` draws.
fn drawn(desk: &mut Desk, side: PaneSide) -> Vec<f64> {
    let view = view(desk, 0, side);
    assert!(view.error.is_none(), "{side:?}: {:?}", view.error);
    view.columns[0].clone()
}

fn save(desk: &mut Desk, source: &str) {
    write_library_script(&mut desk.runtime, "line.js", source, true).expect("replaces");
}

/// The trader commits `values` on the flow pane, as the settings dialog does.
fn commit(desk: &mut Desk, values: Vec<InputValue>) {
    let target = desk.runtime.indicators.registry.slot_kinds()[0].0;
    let slot = target.slot;
    let worker = &(desk.runtime.tabs.runtime_mut(0).pane_mut(target.side)).indicator_worker;
    worker.send(IndicatorCommand::SetInputs {
        slot,
        values: values.clone(),
    });
    (desk.adapter()).apply_indicator_edit(IndicatorEdit::Inputs(target, values));
}

/// A plot changed and saved draws its new values at once on every pane of
/// every tab running it, in the slot it had, hidden where it was hidden; the
/// file watcher has nothing left to reload, and still reloads a later edit
/// made outside.
#[test]
fn a_replaced_script_redraws_at_once_on_every_pane_and_only_once() {
    let mut desk = desk_running();
    let plan = desk.runtime.tabs.plan_open();
    let second = tab_in(&desk.dir, "second", 20);
    desk.runtime.tabs.append(plan, second);
    fill(&mut desk, 1);
    let index = (desk.runtime.indicators.script_library)
        .index_of("line.js")
        .unwrap();
    let at = (desk.runtime.tabs.id_at(1), FLOW);
    let pane = desk.runtime.tabs.runtime_mut(1).pane_mut(FLOW);
    let (_, added) = (desk.runtime.indicators)
        .add_library(&mut **pane, at, index)
        .unwrap();
    desk.runtime.indicators.watch_attachment(added.watch);
    assert_eq!(drawn(&mut desk, FLOW), [25.0, 45.0, 65.0]);
    assert_eq!(drawn(&mut desk, CONTEXT), [1405.0, 1605.0]);
    view(&mut desk, 0, CONTEXT).hidden = true;
    let slot = view(&mut desk, 0, CONTEXT).slot;

    save(
        &mut desk,
        "indicator(\"second\");\nplot(close[0] * 3, \"p\");\n",
    );
    assert_eq!(drawn(&mut desk, FLOW), [30.0, 60.0, 90.0]);
    assert_eq!(drawn(&mut desk, CONTEXT), [2100.0, 2400.0]);
    assert_eq!(view(&mut desk, 1, FLOW).columns[0], [30.0, 60.0, 90.0]);
    let context = view(&mut desk, 0, CONTEXT);
    assert_eq!((context.slot, context.hidden), (slot, true), "its own slot");

    let polled = Instant::now() + Duration::from_secs(5);
    let reloads = desk.runtime.indicators.poll_script_files(polled);
    assert!(reloads.is_empty(), "the watcher has nothing left to reload");
    let path = desk.dir.join("indicators").join("line.js");
    let outside = std::fs::File::options().write(true).open(path).unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    outside.set_modified(later).unwrap();
    let polled = polled + Duration::from_secs(5);
    let reloads = desk.runtime.indicators.poll_script_files(polled);
    assert!(!reloads.is_empty(), "an edit made outside still reloads");
}

/// A version that throws only over one pane's bars: that pane keeps drawing
/// the old one and says why with the line, the others move on.
#[test]
fn a_version_that_throws_on_one_pane_leaves_the_old_one_drawing_there() {
    let mut desk = desk_running();
    let before = drawn(&mut desk, CONTEXT);
    save(
        &mut desk,
        "indicator(\"second\");\nif (close[0] > 750) throw new Error('too high');\nplot(close[0], \"p\");\n",
    );
    assert_eq!(drawn(&mut desk, FLOW), [10.0, 20.0, 30.0]);
    assert!(view(&mut desk, 0, FLOW).stale.is_none());
    assert_eq!(drawn(&mut desk, CONTEXT), before, "the old version draws");
    let context = view(&mut desk, 0, CONTEXT);
    assert_eq!(context.descriptor.title, "first");
    let stale = context.stale.clone().expect("the pane says why");
    assert!(
        stale.contains("line 2") && stale.contains("too high"),
        "{stale}"
    );

    save(&mut desk, "indicator(\"third\");\nplot(close[0], \"p\");\n");
    assert_eq!(drawn(&mut desk, CONTEXT), [700.0, 800.0]);
    let context = view(&mut desk, 0, CONTEXT);
    assert!(context.stale.is_none(), "the next good version clears it");
}

/// A version that throws only with the trader's own input values.
#[test]
fn a_version_that_throws_with_the_saved_inputs_leaves_the_old_one_drawing() {
    let mut desk = desk_running();
    commit(&mut desk, vec![InputValue::Int(9), InputValue::Int(2)]);
    let before = drawn(&mut desk, FLOW);
    assert_eq!(before, [29.0, 49.0, 69.0]);
    save(
        &mut desk,
        "indicator(\"second\");\nconst length = input.int(\"Length\", 5);\nif (length > 8 && close.length > 0) throw new Error('too long');\nplot(close[0], \"p\");\n",
    );
    assert_eq!(drawn(&mut desk, FLOW), before);
    assert!(view(&mut desk, 0, FLOW).stale.is_some());
}

/// Values follow their input's name through a new order, an added input, a
/// removed one and a changed type, on every pane, also when the next version
/// is saved before the panes answered the last, and when a chart opens later
/// from the layout.
#[test]
fn a_changed_input_follows_its_name_through_every_version() {
    let mut desk = desk_running();
    commit(&mut desk, vec![InputValue::Int(7), InputValue::Int(3)]);
    assert_eq!(drawn(&mut desk, FLOW), [37.0, 67.0, 97.0]);

    save(&mut desk, REORDERED);
    save(&mut desk, REORDERED);
    assert_eq!(drawn(&mut desk, FLOW), [1037.0, 1067.0, 1097.0]);
    assert_eq!(drawn(&mut desk, CONTEXT), [3107.0, 3407.0]);
    let values = [3, 1000, 7].map(InputValue::Int);
    assert_eq!(view(&mut desk, 0, FLOW).input_values, values);
    let layouts = desk.runtime.workspace.files.layouts();
    let set = (layouts.book().layouts().iter())
        .find_map(|layout| (!layout.indicators.is_empty()).then(|| layout.indicators.clone()))
        .expect("the layout holds the script");
    let tab = desk.runtime.tabs.active_id();
    let at = (tab, PaneSide::Time(1));
    desk.runtime
        .tabs
        .runtime_mut(0)
        .pane_mut(at.1)
        .indicator_worker = crate::indicator_worker::spawn();
    desk.adapter()
        .indicator_layout()
        .remove_layout_indicators(at);
    desk.adapter().indicator_layout().materialise(at, &set);
    assert_eq!(
        view(&mut desk, 0, at.1).input_values,
        values,
        "a chart opened from the layout reads the same values"
    );

    save(
        &mut desk,
        "indicator(\"fewer\");\nconst scale = input.float(\"Scale\", 0.5);\nconst length = input.int(\"Length\", 5);\nplot(close[0] * scale + length, \"p\");\n",
    );
    assert_eq!(
        drawn(&mut desk, FLOW),
        [12.0, 17.0, 22.0],
        "the retyped input takes its default; the other keeps its value"
    );
}

/// An operator's overlay is on no layout: it reloads with the values it runs,
/// by name too.
#[test]
fn an_overlay_off_the_layout_keeps_its_values_by_name() {
    let mut desk = desk_running();
    let (_, overlay) = crate::indicator_ops::attach_script(
        &mut desk.runtime,
        "line.js".to_owned(),
        FIRST.to_owned(),
        true,
    );
    let slot = SlotId(overlay.slot);
    let side = desk.runtime.active_tab().focused_side();
    let input_values = |desk: &mut Desk| {
        let pane = desk.runtime.tabs.runtime_mut(0).pane_mut(side);
        pane.indicator_worker.flush();
        pane.apply_indicator_events();
        pane.indicators.view_mut(slot).unwrap().input_values.clone()
    };
    let values = [8, 4].map(InputValue::Int).to_vec();
    let pane = desk.runtime.tabs.runtime_mut(0).pane_mut(side);
    (pane.indicator_worker).send(IndicatorCommand::SetInputs { slot, values });
    assert_eq!(input_values(&mut desk), [8, 4].map(InputValue::Int));
    save(&mut desk, REORDERED);
    assert_eq!(input_values(&mut desk), [4, 1000, 8].map(InputValue::Int));
}

/// A replaced Pine file is still the file watcher's to reload.
#[test]
fn a_replaced_pine_file_is_left_to_the_watcher() {
    let mut desk = desk_running();
    write_library_script(&mut desk.runtime, "old.pine", "plot(close)", false).unwrap();
    let index = (desk.runtime.indicators.script_library)
        .index_of("old.pine")
        .unwrap();
    let mut target = desk.runtime.indicators.registry.slot_kinds()[0].0;
    target.slot = SlotId(99);
    let watch = std::time::SystemTime::UNIX_EPOCH;
    (desk.runtime.indicators.registry).watch_script(target, index, watch);
    write_library_script(&mut desk.runtime, "old.pine", "plot(open)", true).unwrap();
    let polled = Instant::now() + Duration::from_secs(5);
    let reloads = desk.runtime.indicators.poll_script_files(polled);
    let names: Vec<_> = reloads.iter().map(|(_, name, _)| name.as_str()).collect();
    assert_eq!(names, ["old.pine"]);
}
