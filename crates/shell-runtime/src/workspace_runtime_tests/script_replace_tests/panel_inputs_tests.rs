//! The open script's number inputs in the script panel: set only once the
//! source on file is checked and the charts run it, and kept over a restart.
use super::*;
use quantick_control_wire::script_editor::EditorResult;

/// `9` and `2` unless the chart sets them, times the close.
const TWO: [&str; 2] = [
    "const length = input.int(\"Length\", 9);",
    "const factor = input.int(\"Factor\", 2);",
];

fn times(length: &str, factor: &str) -> String {
    format!("indicator(\"times\");\n{length}\n{factor}\nplot(close[0] * length * factor, \"p\");\n")
}

/// The script panel, its idle clock its own.
pub(super) struct Panel {
    pub(super) state: EditorState,
    compilation: Compilation,
    epoch: Instant,
    now: u64,
}

type Compilation = Option<(u64, std::sync::mpsc::Receiver<CompileResult>)>;

impl Panel {
    fn closed() -> Self {
        Self {
            state: EditorState::default(),
            compilation: None,
            epoch: Instant::now(),
            now: 0,
        }
    }

    /// Open on `line.js`, checked.
    pub(super) fn open(desk: &mut Desk) -> Self {
        let mut panel = Self::closed();
        let id = "line.js".to_owned();
        panel.act(desk, ScriptEditorAction::Open { id });
        panel.check(desk);
        panel
    }

    pub(super) fn act(&mut self, desk: &mut Desk, action: ScriptEditorAction) {
        let (state, compilation) = (&mut self.state, &mut self.compilation);
        editor_host::apply(&mut panel_host(desk, state, compilation), action).unwrap();
    }

    /// The panel's next idle look and check, to their end.
    pub(super) fn check(&mut self, desk: &mut Desk) {
        let (state, compilation) = (&mut self.state, &mut self.compilation);
        self.now += 2_000;
        check(
            &mut panel_host(desk, state, compilation),
            self.epoch,
            self.now,
        );
    }

    pub(super) fn write(&mut self, desk: &mut Desk, source: &str) {
        let source = source.to_owned();
        self.act(desk, ScriptEditorAction::Type { source });
        self.check(desk);
    }

    pub(super) fn save(&mut self, desk: &mut Desk, source: &str) {
        self.write(desk, source);
        self.act(desk, ScriptEditorAction::Save);
        self.check(desk);
        last_good_tests::settle(desk);
    }

    pub(super) fn text(&self) -> &str {
        &self.state.editor().document.as_ref().expect("open").source
    }

    /// How many of the charts running the script draw an older version.
    pub(super) fn kept_old(&self, desk: &Desk) -> usize {
        focused_editor_pane(&desk.runtime)
            .charts("line.js")
            .kept_old
    }
}

fn panel_host<'a>(
    desk: &'a mut Desk,
    state: &'a mut EditorState,
    compilation: &'a mut Compilation,
) -> ScriptEditorHost<'a, TestShell> {
    ScriptEditorHost {
        state,
        compilation,
        indicators: &mut desk.runtime.indicators,
        tabs: &mut desk.runtime.tabs,
        store: desk.runtime.workspace.files.layouts_mut(),
    }
}

/// The panel over a desk's charts.
struct Bench {
    desk: Desk,
    panel: Panel,
}

impl Bench {
    fn new(desk: Desk) -> Self {
        let panel = Panel::closed();
        Self { desk, panel }
    }
    fn act(&mut self, action: ScriptEditorAction) {
        self.panel.act(&mut self.desk, action);
    }
    fn open(&mut self) {
        let id = "line.js".to_owned();
        self.act(ScriptEditorAction::Open { id });
    }
    fn write(&mut self, source: &str) {
        let source = source.to_owned();
        self.act(ScriptEditorAction::ReplaceSource { source });
        self.act(ScriptEditorAction::Save);
    }
    fn check(&mut self) {
        self.panel.check(&mut self.desk);
    }
    /// The charts take in what their workers answered.
    fn settle(&mut self) {
        for side in [FLOW, CONTEXT] {
            view(&mut self.desk, 0, side);
        }
    }
    fn read(&self) -> EditorResult {
        focused_editor_pane(&self.desk.runtime).inspect(self.panel.state.editor(), &[], 0, 1)
    }
    /// The values the panel would commit with `name` set to `value`.
    fn setting(&self, name: &str, value: i64) -> Option<Vec<InputValue>> {
        let value = NumericValue::Int(value);
        let focused = focused_editor_pane(&self.desk.runtime);
        let edited =
            focused.numeric_input(self.panel.state.editor(), false, "line.js", name, &value);
        edited.ok().map(|(_, values)| values)
    }
    fn assert_shut(&self, name: &str) {
        assert_eq!(self.setting(name, 4), None);
        assert!(self.read().numeric_inputs.is_empty());
    }
}

#[test]
fn a_changed_declaration_is_set_only_once_checked_and_running() {
    for length in [
        "const length = input.int(\"Period\", 17, { min: 1, max: 30 });",
        "const length = input.float(\"Length\", 17, { min: 1, max: 30 });",
        "const length = input.int(\"Length\", 17, { min: 1, max: 20 });",
    ] {
        let mut bench = Bench::new(desk_running());
        bench.open();
        bench.write(&times(TWO[0], TWO[1]));
        bench.check();
        bench.settle();
        assert!(bench.setting("Factor", 4).is_some(), "the panel is ready");

        bench.write(&times(length, "const factor = input.int(\"Factor\", 5);"));
        bench.assert_shut("Factor");
        bench.check();
        // The workers may have finished, but the charts have not read it: the
        // old declaration cannot authorise an edit.
        bench.assert_shut("Factor");
        bench.settle();
        let values = bench.setting("Factor", 4).expect("checked and running");
        // The first input was never set: the edit carries its new default.
        let seventeen = match length.contains("float") {
            true => InputValue::Float(17.0),
            false => InputValue::Int(17),
        };
        assert_eq!(values, [seventeen, InputValue::Int(4)]);
        let read = bench.read().numeric_inputs;
        assert_eq!(read[1].value, NumericValue::Int(5));
        let expected = FLOW_CLOSES.map(|close| (close * 17 * 5) as f64);
        assert_eq!(drawn(&mut bench.desk, FLOW), expected);
    }
}

#[test]
fn a_source_just_opened_is_set_only_once_checked() {
    let mut bench = Bench::new(desk_running());
    bench.settle();
    bench.open();
    assert_eq!(bench.setting("Length", 4), None);
    bench.check();
    assert!(bench.setting("Length", 4).is_some());

    let before = drawn(&mut bench.desk, FLOW);
    let file = bench.desk.dir.join("indicators").join("line.js");
    write_outside(&file, &times(TWO[0], TWO[1]));
    bench.open();
    bench.assert_shut("Length");
    bench.check();
    assert_eq!(
        drawn(&mut bench.desk, FLOW),
        before,
        "reading draws nothing"
    );
    assert_eq!(bench.setting("Length", 3), None);
    watch(&mut bench.desk);
    bench.settle();
    assert!(bench.setting("Factor", 3).is_some());
    assert_eq!(bench.read().numeric_inputs[1].name, "Factor");
}

/// A copy written in the panel, its input set on the chart, then a new start
/// from the saved layout: same title, same line, the original untouched.
#[test]
fn a_copy_written_in_the_panel_opens_the_same_after_a_restart() {
    let mut desk = Desk::new();
    let library = desk.dir.join("indicators");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join("base.js"), FIRST).unwrap();
    desk.runtime.indicators.script_library = ScriptLibrary::open(&library);
    desk.adapter().maintain_layouts();
    fill(&mut desk, 0);
    let mut bench = Bench::new(desk);
    let (id, new_id) = ("base.js".to_owned(), "line.js".to_owned());
    bench.act(ScriptEditorAction::Copy { id, new_id });
    let runtime = &mut bench.desk.runtime;
    let index = (runtime.indicators.script_library).index_of("line.js");
    let edit = crate::indicator_ops::add_library_script_at(runtime, index.unwrap());
    (bench.desk.adapter()).apply_indicator_edit(edit.expect("attached"));
    bench.settle();
    let source = times(TWO[0], TWO[1]);
    bench.write(&source);
    bench.check();
    bench.settle();
    commit_on(&mut bench.desk, FLOW, &[4, 2]);
    let line = drawn(&mut bench.desk, FLOW);
    assert_eq!(line, FLOW_CLOSES.map(|close| (close * 8) as f64));
    bench.act(ScriptEditorAction::Close);

    let saved = toml::to_string(&saved_set(&bench.desk)[0]).unwrap();
    let restored = vec![toml::from_str(&saved).unwrap()];
    let mut desk = Desk::new();
    desk.runtime.indicators.script_library = ScriptLibrary::open(&library);
    fill(&mut desk, 0);
    let flow = (desk.runtime.tabs.active_id(), FLOW);
    (desk.adapter().indicator_layout()).materialise(flow, &restored);
    assert_eq!(view(&mut desk, 0, FLOW).label(), "times");
    assert_eq!(drawn(&mut desk, FLOW), line);
    let mut bench = Bench::new(desk);
    bench.open();
    assert_eq!(bench.panel.state.editor().text(), source);
    assert_eq!(
        std::fs::read_to_string(library.join("base.js")).unwrap(),
        FIRST
    );
}
