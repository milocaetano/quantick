//! A replaced library script on the real engine and the real workers: every
//! pane running it redraws the new version in its own slot, and a version
//! that throws on one pane leaves that pane drawing the old one.

use quantick_chart::indicator_session::IndicatorCommand;
use quantick_chart::indicator_views::IndicatorView;
use quantick_control_wire::script_editor::NumericValue;
use quantick_indicators::InputValue;
use quantick_stores::script_editor::ScriptEditor;
use quantick_stores::script_library::{ScriptEditorAction, ScriptLibrary, ScriptLibraryPort};
use quantick_ui_model::Model as _;
use quantick_ui_model::indicator_settings::{Change, Effects, Intent, Model, State};
use quantick_ui_model::script_editor::{Charts, State as EditorState};
use quantick_ui_model::script_editor_host::{self as editor_host, EditorHost as _};
use quantick_workspace::indicator_document::SavedIndicator;

use super::*;
use crate::indicator_ops::{apply_settings_change, focused_editor_pane, write_library_script};
use crate::workspace_owners::ScriptEditorHost;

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

/// [`REORDERED`], throwing on the context pane's bars only.
const THROWS_ON_CONTEXT: &str = "indicator(\"second\");
const scale = input.int(\"Scale\", 2);
const shift = input.int(\"Shift\", 1000);
const length = input.int(\"Length\", 5);
if (close[0] > 500) throw new Error('too high');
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
    desk_running_file("line.js")
}

fn desk_running_file(name: &str) -> Desk {
    let mut desk = Desk::new();
    let library = desk.dir.join("indicators");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join(name), FIRST).unwrap();
    desk.runtime.indicators.script_library = ScriptLibrary::open(&library);
    desk.adapter().maintain_layouts();
    fill(&mut desk, 0);
    let index = (desk.runtime.indicators.script_library)
        .index_of(name)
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

/// The trader commits `values` on tab 0's `side`, as the settings dialog does.
fn commit_on(desk: &mut Desk, side: PaneSide, values: &[i64]) {
    let mut owners = desk.runtime.indicators.registry.script_slots("line.js");
    let target = owners.find(|owner| owner.side == side).expect("running");
    drop(owners);
    let change = Change::Inputs {
        target,
        values: values.iter().copied().map(InputValue::Int).collect(),
        commit: true,
    };
    let edit = apply_settings_change(&desk.runtime, change).expect("a live slot");
    desk.adapter().apply_indicator_edit(edit);
}

/// The set the layout holding the script saves.
fn saved_set(desk: &Desk) -> Vec<SavedIndicator> {
    let layouts = desk.runtime.workspace.files.layouts().book().layouts();
    let holding = layouts.iter().find(|layout| !layout.indicators.is_empty());
    holding.expect("the script is saved").indicators.clone()
}

/// The input values a chart opened from the saved layout runs, as after a
/// restart.
fn reopened(desk: &mut Desk) -> Vec<InputValue> {
    let set = saved_set(desk);
    let at = (desk.runtime.tabs.active_id(), PaneSide::Time(1));
    let pane = desk.runtime.tabs.runtime_mut(0).pane_mut(at.1);
    pane.indicator_worker = crate::indicator_worker::spawn();
    let mut adapter = desk.adapter();
    adapter.indicator_layout().remove_layout_indicators(at);
    adapter.indicator_layout().materialise(at, &set);
    view(desk, 0, at.1).input_values.clone()
}

/// A script goes by its file name, a chart opened later included, and draws
/// under its own title; the lists show neither path nor suffix.
#[test]
fn script_titles_preserve_identity() {
    let name = "legacy_signal.JS";
    let mut desk = desk_running_file(name);
    reopened(&mut desk);
    for side in [FLOW, PaneSide::Time(1)] {
        let view = view(&mut desk, 0, side);
        assert_eq!(view.label(), "first", "the script's own title");
        assert_eq!(view.kind.as_ref(), "script.legacy_signal.JS");
    }
    let library = &desk.runtime.indicators.script_library;
    let document = ScriptLibraryPort::read(library, name).unwrap();
    assert_eq!((&*document.id, &*document.title), (name, "legacy signal"));
    let listed = quantick_stores::indicator_picker::Picker::default().entries(library.entries());
    let suffix = |name: &str| name.to_ascii_lowercase().ends_with(".js");
    assert!(listed.iter().all(|entry| !suffix(&entry.name)));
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
    commit_on(&mut desk, FLOW, &[9, 2]);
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
    commit_on(&mut desk, FLOW, &[7, 3]);
    assert_eq!(drawn(&mut desk, FLOW), [37.0, 67.0, 97.0]);

    save(&mut desk, REORDERED);
    save(&mut desk, REORDERED);
    assert_eq!(drawn(&mut desk, FLOW), [1037.0, 1067.0, 1097.0]);
    assert_eq!(drawn(&mut desk, CONTEXT), [3107.0, 3407.0]);
    let values = [3, 1000, 7].map(InputValue::Int);
    assert_eq!(view(&mut desk, 0, FLOW).input_values, values);
    assert_eq!(
        reopened(&mut desk),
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

/// The context pane still runs the old version, which orders its inputs
/// another way: an edit on the pane running the new one reaches it by name,
/// and is saved in the new order.
#[test]
fn an_edit_on_the_good_chart_reaches_a_stale_one_by_name() {
    let mut desk = desk_running();
    commit_on(&mut desk, FLOW, &[7, 3]);
    assert_eq!(drawn(&mut desk, CONTEXT), [2107.0, 2407.0]);
    save(&mut desk, THROWS_ON_CONTEXT);
    assert_eq!(drawn(&mut desk, FLOW), [1037.0, 1067.0, 1097.0]);
    assert!(view(&mut desk, 0, CONTEXT).stale.is_some());

    commit_on(&mut desk, FLOW, &[4, 1200, 7]);
    assert_eq!(drawn(&mut desk, FLOW), [1247.0, 1287.0, 1327.0]);
    let context = view(&mut desk, 0, CONTEXT).input_values.clone();
    assert_eq!(context, [7, 4].map(InputValue::Int));
    assert_eq!(drawn(&mut desk, CONTEXT), [2807.0, 3207.0]);
    assert_eq!(reopened(&mut desk), [4, 1200, 7].map(InputValue::Int));
}

/// An edit on the stale pane reaches the others by name too; an input only
/// the new version declares keeps the value the trader gave it.
#[test]
fn an_edit_on_the_stale_chart_keeps_the_inputs_it_does_not_have() {
    let mut desk = desk_running();
    commit_on(&mut desk, FLOW, &[7, 3]);
    save(&mut desk, THROWS_ON_CONTEXT);
    assert!(view(&mut desk, 0, FLOW).stale.is_none());
    commit_on(&mut desk, FLOW, &[3, 1200, 7]);
    assert!(view(&mut desk, 0, CONTEXT).stale.is_some());

    commit_on(&mut desk, CONTEXT, &[7, 9]);
    assert_eq!(drawn(&mut desk, CONTEXT), [6307.0, 7207.0]);
    assert_eq!(drawn(&mut desk, FLOW), [1297.0, 1387.0, 1477.0]);
    let expected = [9, 1200, 7].map(InputValue::Int);
    assert_eq!(view(&mut desk, 0, FLOW).input_values, expected);
    assert_eq!(reopened(&mut desk), expected);
}

/// An edit made before the panes answered the save still names the inputs of
/// the version the trader was looking at.
#[test]
fn an_edit_that_overtakes_the_reload_binds_by_name() {
    let mut desk = desk_running();
    assert_eq!(drawn(&mut desk, FLOW), [25.0, 45.0, 65.0]);
    save(&mut desk, REORDERED);
    commit_on(&mut desk, FLOW, &[7, 3]);
    let expected = [3, 1000, 7].map(InputValue::Int);
    assert_eq!(view(&mut desk, 0, FLOW).input_values, expected);
    assert_eq!(view(&mut desk, 0, CONTEXT).input_values, expected);
    assert_eq!(reopened(&mut desk), expected);
}

/// The script editor open on the version the charts showed before a save they
/// have not answered yet: it reads each saved value under its own input, and
/// setting one changes no other, on any chart or in the layout.
#[test]
fn a_numeric_edit_that_overtakes_the_reload_keeps_the_other_inputs() {
    let mut desk = desk_running();
    commit_on(&mut desk, FLOW, &[7, 3]);
    let inputs = view(&mut desk, 0, CONTEXT).descriptor.inputs.clone();
    view(&mut desk, 0, FLOW);
    let mut editor = ScriptEditor::default();
    let open = ScriptEditorAction::Open {
        id: "line.js".into(),
    };
    (editor.dispatch(&mut desk.runtime.indicators.script_library, open)).unwrap();
    editor.complete(editor.revision, None, inputs);

    save(&mut desk, REORDERED);
    let focused = focused_editor_pane(&desk.runtime);
    let read = focused.inspect(&editor, &[], 0, 1).numeric_inputs;
    let read: Vec<_> = (read.into_iter())
        .map(|input| (input.name, input.value))
        .collect();
    let row = |name: &str, value| (name.to_owned(), NumericValue::Int(value));
    assert_eq!(read, [row("Length", 7), row("Scale", 3)]);
    let scale = NumericValue::Int(4);
    let (target, values) = (focused.numeric_input(&editor, false, "line.js", "Scale", &scale))
        .expect("the editor is ready");
    assert_eq!(target.side, CONTEXT, "the focused chart");
    assert_eq!(values, [7, 4].map(InputValue::Int));

    commit_on(&mut desk, CONTEXT, &[7, 4]);
    let expected = [4, 1000, 7].map(InputValue::Int);
    assert_eq!(view(&mut desk, 0, FLOW).input_values, expected);
    assert_eq!(view(&mut desk, 0, CONTEXT).input_values, expected);
    assert_eq!(reopened(&mut desk), expected);
}

/// The panel's idle check of the open script, due from `at` milliseconds
/// after `epoch`, to its end.
fn check(host: &mut ScriptEditorHost<'_, TestShell>, epoch: Instant, at: u64) {
    for after in [at, at + 400] {
        editor_host::tick(host, epoch, epoch + Duration::from_millis(after));
    }
    let started = Instant::now();
    while host.state.editor().validation_pending() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the check ends"
        );
        std::thread::yield_now();
        if let Some(intent) = editor_host::completion(host.compilation) {
            editor_host::settle(host, intent);
        }
    }
}

/// The panel's host over the desk's owners.
macro_rules! host {
    ($desk:ident, $state:expr, $compilation:expr) => {
        ScriptEditorHost {
            state: &mut $state,
            compilation: &mut $compilation,
            indicators: &mut $desk.runtime.indicators,
            tabs: &mut $desk.runtime.tabs,
            store: $desk.runtime.workspace.files.layouts_mut(),
        }
    };
}

#[path = "script_replace_tests/panel_inputs_tests.rs"]
mod panel_inputs_tests;

/// The panel's Save on a script two charts run, over a draft still being typed
/// or one the idle save already wrote: every chart moves to it at once by input
/// name, and the check that ends last leaves them there.
#[test]
fn a_save_from_the_panel_reloads_every_chart_by_name() {
    for idle_save_first in [false, true] {
        let mut desk = desk_running();
        commit_on(&mut desk, FLOW, &[7, 3]);
        assert_eq!(drawn(&mut desk, FLOW), [37.0, 67.0, 97.0]);
        assert_eq!(drawn(&mut desk, CONTEXT), [2107.0, 2407.0]);
        let slot = view(&mut desk, 0, FLOW).slot;
        let (mut state, mut compilation) = (EditorState::default(), None);
        let epoch = Instant::now();
        let mut host = host!(desk, state, compilation);
        let (id, source) = ("line.js".to_owned(), REORDERED.to_owned());
        editor_host::apply(&mut host, ScriptEditorAction::Open { id }).unwrap();
        check(&mut host, epoch, 0);
        editor_host::apply(&mut host, ScriptEditorAction::ReplaceSource { source }).unwrap();
        if idle_save_first {
            for after in [1000, 1350] {
                editor_host::tick(&mut host, epoch, epoch + Duration::from_millis(after));
            }
            assert!(host.compilation.is_some(), "saved, its check not read yet");
        }
        editor_host::apply(&mut host, ScriptEditorAction::Save).unwrap();

        let expected = [3, 1000, 7].map(InputValue::Int);
        let reads = |desk: &mut Desk| {
            let flow = view(desk, 0, FLOW);
            assert_eq!(flow.input_values, expected);
            assert_eq!((flow.label(), flow.slot), ("reordered", slot));
            assert_eq!(view(desk, 0, CONTEXT).input_values, expected);
            assert_eq!(drawn(desk, FLOW), [1037.0, 1067.0, 1097.0]);
            assert_eq!(drawn(desk, CONTEXT), [3107.0, 3407.0]);
        };
        reads(&mut desk);
        let mut host = host!(desk, state, compilation);
        check(&mut host, epoch, 1400);
        assert!(!state.editor().dirty);
        reads(&mut desk);
        assert_eq!(reopened(&mut desk), expected);
        let (editor, scale) = (state.editor(), NumericValue::Int(4));
        let focused = focused_editor_pane(&desk.runtime);
        let edited = focused.numeric_input(editor, false, "line.js", "Scale", &scale);
        let (_, values) = edited.expect("the editor knows the version it saved");
        assert_eq!(values, [4, 1000, 7].map(InputValue::Int));
    }
}

/// A source with an error is on file, and the charts keep drawing the version
/// before it and say so; the next good one clears that, its inputs still by
/// name.
#[test]
fn a_broken_save_leaves_the_last_good_version_drawing_and_marked_stale() {
    for shown in [true, false] {
        let mut desk = desk_running();
        commit_on(&mut desk, FLOW, &[7, 3]);
        let before = drawn(&mut desk, FLOW);
        let set = saved_set(&desk);
        if !shown {
            close_charts(&mut desk, &set);
        }
        let (mut state, mut compilation) = (EditorState::default(), None);
        let id = "line.js".to_owned();
        let mut host = host!(desk, state, compilation);
        editor_host::apply(&mut host, ScriptEditorAction::Open { id }).unwrap();
        let mut write = |desk: &mut Desk, source: &str| {
            let source = source.to_owned();
            let mut host = host!(desk, state, compilation);
            editor_host::apply(&mut host, ScriptEditorAction::Type { source }).unwrap();
            editor_host::apply(&mut host, ScriptEditorAction::Save).unwrap();
        };
        write(&mut desk, "plot(;");
        let on_file = desk.dir.join("indicators").join("line.js");
        assert_eq!(std::fs::read_to_string(on_file).unwrap(), "plot(;");
        if shown {
            assert_eq!(drawn(&mut desk, FLOW), before);
            assert!(view(&mut desk, 0, FLOW).stale.is_some());
            let charts = focused_editor_pane(&desk.runtime).charts("line.js");
            assert_eq!((charts.on, charts.kept_old), (3, 1), "the one read so far");
        }
        write(&mut desk, REORDERED);
        if shown {
            assert_eq!(drawn(&mut desk, FLOW), [1037.0, 1067.0, 1097.0]);
            assert!(view(&mut desk, 0, FLOW).stale.is_none());
        }
        assert_eq!(reopened(&mut desk), [3, 1000, 7].map(InputValue::Int));
    }
}

/// Another program writes `source` at `path`, a minute from now.
fn write_outside(path: &std::path::Path, source: &str) {
    std::fs::write(path, source).unwrap();
    let outside = std::fs::File::options().write(true).open(path).unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    outside.set_modified(later).unwrap();
}

/// The file watcher's next look, which reloads what changed.
fn watch(desk: &mut Desk) {
    let runtime = &mut desk.runtime;
    quantick_ui_model::script_reload::reload_changed(
        &mut runtime.indicators,
        &mut quantick_ui_model::tab_layout::Tabs(&mut runtime.tabs),
        runtime.workspace.files.layouts(),
        Instant::now() + Duration::from_secs(5),
    );
}

/// A default changed in the file, outside or in the editor, reaches an input
/// the trader never set; one they set keeps its value, which the editor reads
/// at once. A chart reopened reads the same.
#[test]
fn a_changed_default_reaches_only_the_inputs_never_set() {
    for (set, by_editor) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut desk = desk_running();
        let (mut state, mut compilation) = (EditorState::default(), None);
        let source = FIRST.replace("\"Length\", 5", "\"Length\", 17");
        assert_ne!(source, FIRST);
        let actions = [
            ScriptEditorAction::Open {
                id: "line.js".to_owned(),
            },
            ScriptEditorAction::ReplaceSource {
                source: source.clone(),
            },
        ];
        for side in [FLOW, CONTEXT] {
            view(&mut desk, 0, side);
        }
        for (at, action) in actions
            .into_iter()
            .take(1 + usize::from(by_editor))
            .enumerate()
        {
            let mut host = ScriptEditorHost {
                state: &mut state,
                compilation: &mut compilation,
                indicators: &mut desk.runtime.indicators,
                tabs: &mut desk.runtime.tabs,
                store: desk.runtime.workspace.files.layouts_mut(),
            };
            editor_host::apply(&mut host, action).unwrap();
            check(&mut host, Instant::now(), 0);
            if at == 0 && set {
                commit_on(&mut desk, FLOW, &[4, 2]);
                let read = focused_editor_pane(&desk.runtime).inspect(state.editor(), &[], 0, 1);
                assert_eq!(read.numeric_inputs[0].value, NumericValue::Int(4));
            }
        }
        if !by_editor {
            write_outside(&desk.dir.join("indicators").join("line.js"), &source);
            watch(&mut desk);
        }
        let length = if set { 4 } else { 17 };
        let expected = [length, 2].map(InputValue::Int);
        for side in [FLOW, CONTEXT] {
            assert_eq!(view(&mut desk, 0, side).input_values, expected);
        }
        let drawn = drawn(&mut desk, FLOW);
        assert_eq!(drawn, [20, 40, 60].map(|twice| (twice + length) as f64));
        assert_eq!(saved_set(&desk)[0].inputs.is_empty(), !set);
        assert_eq!(reopened(&mut desk), expected);
    }
}

/// The editor holds text read before the file changed: neither a Save of it,
/// unedited, nor the end of its check puts it back over the newer version, and
/// the input edits it knows are refused until the script is opened again.
#[test]
fn an_older_text_in_the_editor_never_replaces_the_newer_file() {
    let mut desk = desk_running();
    let path = desk.dir.join("indicators").join("line.js");
    let (mut state, mut compilation) = (EditorState::default(), None);
    let open = || ScriptEditorAction::Open {
        id: "line.js".to_owned(),
    };
    let mut host = ScriptEditorHost {
        state: &mut state,
        compilation: &mut compilation,
        indicators: &mut desk.runtime.indicators,
        tabs: &mut desk.runtime.tabs,
        store: desk.runtime.workspace.files.layouts_mut(),
    };
    editor_host::apply(&mut host, open()).unwrap();
    write_outside(&path, REORDERED);
    editor_host::apply(&mut host, ScriptEditorAction::Save).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), REORDERED);

    watch(&mut desk);
    let newer = [1025.0, 1045.0, 1065.0];
    assert_eq!(
        drawn(&mut desk, FLOW),
        newer,
        "the watcher still reloads it"
    );
    assert_eq!(drawn(&mut desk, CONTEXT), [2405.0, 2605.0]);

    let (revision, opened) = (state.editor().revision, state.editor().document.clone());
    let engine = crate::scripts::script_runtime();
    let checked = editor_host::validation(revision, opened.unwrap(), engine);
    assert_eq!(checked.error, None);
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    sender.send(checked).unwrap();
    compilation = Some((revision, receiver));
    let mut host = ScriptEditorHost {
        state: &mut state,
        compilation: &mut compilation,
        indicators: &mut desk.runtime.indicators,
        tabs: &mut desk.runtime.tabs,
        store: desk.runtime.workspace.files.layouts_mut(),
    };
    let ended = editor_host::completion(host.compilation).unwrap();
    editor_host::settle(&mut host, ended);
    assert_eq!(drawn(&mut desk, FLOW), newer);
    let (scale, epoch) = (NumericValue::Int(4), Instant::now());
    let edit = |desk: &Desk, state: &EditorState| {
        let focused = focused_editor_pane(&desk.runtime);
        let edited = focused.numeric_input(state.editor(), false, "line.js", "Scale", &scale);
        edited.map(|(_, values)| values)
    };
    let refused = quantick_control_wire::indicator_host::IndicatorRefusal::NotValidated;
    assert_eq!(edit(&desk, &state), Err(refused));

    let mut host = ScriptEditorHost {
        state: &mut state,
        compilation: &mut compilation,
        indicators: &mut desk.runtime.indicators,
        tabs: &mut desk.runtime.tabs,
        store: desk.runtime.workspace.files.layouts_mut(),
    };
    editor_host::apply(&mut host, open()).unwrap();
    check(&mut host, epoch, 0);
    let values = [4, 1000, 5].map(InputValue::Int);
    assert_eq!(edit(&desk, &state).unwrap(), values);
}

/// The settings window is open with `Length` 9 only previewed when an agent
/// replaces the script: it follows its chart to the new inputs, keeps each
/// value under its name and previews the draft on the new version.
#[test]
fn an_open_settings_window_follows_a_replaced_script() {
    let mut desk = desk_running();
    commit_on(&mut desk, FLOW, &[7, 3]);
    let mut owners = desk.runtime.indicators.registry.script_slots("line.js");
    let target = owners.find(|owner| owner.side == FLOW).expect("running");
    drop(owners);
    let mut window = State::default();
    let open = Intent::open_on(target, view(&mut desk, 0, FLOW));
    Model::update(&mut window, open);
    let (index, value) = (0, InputValue::Int(9));
    Model::update(&mut window, Intent::EditInput { index, value });
    let preview = |desk: &mut Desk, effects: Effects| {
        for change in effects.changes {
            assert!(apply_settings_change(&desk.runtime, change).is_none());
        }
    };
    preview(&mut desk, Model::update(&mut window, Intent::Preview));
    assert_eq!(drawn(&mut desk, FLOW), [39.0, 69.0, 99.0]);

    save(&mut desk, REORDERED);
    let by_name = desk.runtime.indicators.reloads_by_name(target);
    let shown = view(&mut desk, 0, FLOW);
    let observed = window.observe(Some(target), Some(shown), by_name);
    for intent in observed.into_iter().flatten() {
        preview(&mut desk, Model::update(&mut window, intent));
    }
    let dialog = window.dialog().expect("still open");
    assert_eq!(dialog.draft, [3, 1000, 9].map(InputValue::Int));
    assert_eq!(dialog.committed, [3, 1000, 7].map(InputValue::Int));
    assert_eq!(drawn(&mut desk, FLOW), [1039.0, 1069.0, 1099.0]);
    let shown = view(&mut desk, 0, FLOW);
    let settled = window.observe(Some(target), Some(shown), by_name);
    for intent in settled.into_iter().flatten() {
        assert_eq!(Model::update(&mut window, intent), Effects::default());
    }
}

/// Take the script off every chart of the tab, leaving `set` saved.
fn close_charts(desk: &mut Desk, set: &[SavedIndicator]) {
    let tab = desk.runtime.tabs.active_id();
    let mut adapter = desk.adapter();
    for side in [FLOW, CONTEXT, PaneSide::Time(1)] {
        (adapter.indicator_layout()).remove_layout_indicators((tab, side));
    }
    let layout = desk.runtime.workspace.files.layouts().book().active_id();
    let store = desk.runtime.workspace.files.layouts_mut();
    *store.session_mut().indicators_mut(layout).unwrap() = set.to_vec();
}

/// A workspace brings values saved for the file as it is now, which was put
/// back outside while no chart ran it: the order the last save here left does
/// not apply to them.
#[test]
fn a_workspace_switch_forgets_the_order_of_the_last_save() {
    let mut desk = desk_running();
    commit_on(&mut desk, FLOW, &[7, 3]);
    assert_eq!(drawn(&mut desk, FLOW), [37.0, 67.0, 97.0]);
    let before = saved_set(&desk);
    save(&mut desk, REORDERED);
    close_charts(&mut desk, &[]);
    std::fs::write(desk.dir.join("indicators").join("line.js"), FIRST).unwrap();

    let at = (desk.runtime.tabs.active_id(), FLOW);
    desk.adapter().indicator_layout().show(at, &before);
    assert_eq!(drawn(&mut desk, FLOW), [37.0, 67.0, 97.0]);
    save(&mut desk, REORDERED);
    assert_eq!(drawn(&mut desk, FLOW), [1037.0, 1067.0, 1097.0]);
}

/// A layout no open chart shows is put in the new order too, read off the
/// file the save replaces.
#[test]
fn a_layout_on_no_chart_keeps_its_values_by_name() {
    let mut desk = desk_running();
    commit_on(&mut desk, FLOW, &[7, 3]);
    let set = saved_set(&desk);
    close_charts(&mut desk, &set);
    save(&mut desk, REORDERED);
    assert_eq!(reopened(&mut desk), [3, 1000, 7].map(InputValue::Int));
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
    (pane.indicator_worker).send(IndicatorCommand::set_inputs(slot, values));
    assert_eq!(input_values(&mut desk), [8, 4].map(InputValue::Int));
    save(&mut desk, REORDERED);
    assert_eq!(input_values(&mut desk), [4, 1000, 8].map(InputValue::Int));
}

/// One frame's requests settle in order, a refused one between the others.
#[test]
fn a_batch_settles_success_and_refusal_before_the_next_request() {
    let mut desk = desk_running();
    let (mut state, mut compilation) = (EditorState::default(), None);
    let mut host = ScriptEditorHost {
        state: &mut state,
        compilation: &mut compilation,
        indicators: &mut desk.runtime.indicators,
        tabs: &mut desk.runtime.tabs,
        store: desk.runtime.workspace.files.layouts_mut(),
    };
    let (id, new_id) = ("ema.js".to_owned(), "batch.js".to_owned());
    let replace = |source: &str| ScriptEditorAction::ReplaceSource {
        source: source.to_owned(),
    };
    let actions = vec![
        ScriptEditorAction::Open { id: id.clone() },
        replace("plot(low)"),
        ScriptEditorAction::Copy { id, new_id },
        replace("plot(high)"),
        ScriptEditorAction::Save,
    ];
    let now = Instant::now();
    let refusals = host.frame(actions, now, now);
    let refusals: Vec<_> = refusals.iter().map(ToString::to_string).collect();
    let read_only = "built-in scripts are read-only; create an editable copy";
    assert_eq!(refusals, [read_only]);
    let open = host.state.editor().document.clone().unwrap();
    assert_eq!(
        (open.id.as_str(), open.source.as_str()),
        ("batch.js", "plot(high)")
    );
    assert_eq!(host.library().read("batch.js").unwrap(), open);
    editor_host::apply(&mut host, ScriptEditorAction::Close).expect("on file already");
}

/// A version that throws on one chart: the panel's footer reads that chart's
/// own mark, and a version that runs there clears it.
#[test]
fn the_charts_that_kept_the_old_version_are_counted_by_their_marks() {
    let mut desk = desk_running();
    for (source, kept_old) in [(FIRST, 0), (THROWS_ON_CONTEXT, 1), (REORDERED, 0)] {
        save(&mut desk, source);
        for side in [FLOW, CONTEXT] {
            view(&mut desk, 0, side);
        }
        let focused = focused_editor_pane(&desk.runtime);
        let charts = Charts {
            on: 3,
            kept_old,
            stopped: 0,
        };
        assert_eq!(focused.charts("line.js"), charts, "{source}");
        assert_eq!(focused.charts("other.js"), Charts::default());
    }
    view(&mut desk, 0, FLOW).error = Some(quantick_indicators::EvalError {
        bar_index: 0,
        message: "line 1: no".to_owned(),
    });
    let charts = focused_editor_pane(&desk.runtime).charts("line.js");
    assert_eq!((charts.on, charts.kept_old, charts.stopped), (3, 0, 1));
}

#[path = "script_replace_tests/broken_strategy_tests.rs"]
mod broken_strategy_tests;
#[path = "script_replace_tests/last_good_tests.rs"]
mod last_good_tests;
#[path = "script_replace_tests/time_input_probe_tests.rs"]
mod time_input_probe_tests;
