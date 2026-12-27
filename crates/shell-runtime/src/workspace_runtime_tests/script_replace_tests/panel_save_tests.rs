//! Saving, closing and discarding in the script panel together with the kept
//! last working version: what the charts draw, what the file holds and what
//! is kept, now and after a restart.

use super::*;

/// [`FIRST`], throwing on every bar.
const THROWS: &str = "indicator(\"t\");
const length = input.int(\"Length\", 5);
const scale = input.int(\"Scale\", 2);
if (close[0] > 0) throw new Error('later');
plot(close[0] * scale + length, \"p\");
";
/// [`FIRST`] with the inputs `[7, 3]` the trader set, and [`REORDERED`] with
/// the same two by name.
const SET_ON_FLOW: [f64; 3] = [37.0, 67.0, 97.0];
const SET_ON_CONTEXT: [f64; 2] = [2107.0, 2407.0];
const REORDERED_ON_FLOW: [f64; 3] = [1037.0, 1067.0, 1097.0];
const REORDERED_ON_CONTEXT: [f64; 2] = [3107.0, 3407.0];

/// The script panel with `line.js` open.
struct Panel {
    state: EditorState,
    compilation: Compilation,
    epoch: Instant,
    now: u64,
}

type Compilation = Option<(
    u64,
    std::sync::mpsc::Receiver<quantick_ui_model::script_editor_host::CompileResult>,
)>;

impl Panel {
    fn open(desk: &mut Desk) -> Self {
        let mut panel = Self {
            state: EditorState::default(),
            compilation: None,
            epoch: Instant::now(),
            now: 0,
        };
        let id = "line.js".to_owned();
        panel.act(desk, ScriptEditorAction::Open { id });
        panel.check(desk);
        panel
    }

    fn act(&mut self, desk: &mut Desk, action: ScriptEditorAction) {
        let (state, compilation) = (&mut self.state, &mut self.compilation);
        editor_host::apply(&mut panel_host(desk, state, compilation), action).unwrap();
    }

    /// The panel's next idle look and check, to their end.
    fn check(&mut self, desk: &mut Desk) {
        let (state, compilation) = (&mut self.state, &mut self.compilation);
        self.now += 2_000;
        check(
            &mut panel_host(desk, state, compilation),
            self.epoch,
            self.now,
        );
    }

    fn write(&mut self, desk: &mut Desk, source: &str) {
        let source = source.to_owned();
        self.act(desk, ScriptEditorAction::Type { source });
        self.check(desk);
    }

    fn save(&mut self, desk: &mut Desk, source: &str) {
        self.write(desk, source);
        self.act(desk, ScriptEditorAction::Save);
        self.check(desk);
        settle(desk);
    }

    fn text(&self) -> &str {
        &self.state.editor().document.as_ref().expect("open").source
    }

    /// How many of the charts running the script draw an older version.
    fn kept_old(&self, desk: &Desk) -> usize {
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

fn kept(desk: &Desk) -> Option<String> {
    std::fs::read_to_string(desk.dir.join("indicators/last-good/line.js")).ok()
}

fn on_file(desk: &Desk) -> String {
    std::fs::read_to_string(file(desk)).unwrap()
}

/// Both charts draw these, marked stale with `reason`, or not at all.
fn expect(desk: &mut Desk, (flow, context): (&[f64], &[f64]), reason: Option<&str>, case: &str) {
    assert_eq!(drawn(desk, FLOW), flow, "{case}");
    assert_eq!(drawn(desk, CONTEXT), context, "{case}");
    for side in [FLOW, CONTEXT] {
        let stale = view(desk, 0, side).stale.clone();
        match reason {
            Some(reason) => assert!(
                stale.as_ref().is_some_and(|stale| stale.contains(reason)),
                "{case}: {stale:?}"
            ),
            None => assert_eq!(stale, None, "{case}"),
        }
    }
}

/// `line.js` running with the trader's own inputs, everything settled.
fn desk_set() -> Desk {
    let mut desk = desk_running();
    commit_on(&mut desk, FLOW, &[7, 3]);
    settle(&mut desk);
    assert_eq!(kept(&desk).as_deref(), Some(FIRST));
    desk
}

/// A broken text saved, once or twice, leaves the line with the inputs it had
/// and says why, now and after each restart; the panel shows the broken text.
/// Mended and saved, now or after the restarts, the mark goes and the new
/// text is the one kept.
#[test]
fn a_broken_save_keeps_the_line_until_it_is_mended() {
    let old = (&SET_ON_FLOW[..], &SET_ON_CONTEXT[..]);
    let new = (&REORDERED_ON_FLOW[..], &REORDERED_ON_CONTEXT[..]);
    for (saves, reason) in [
        (&[BROKEN][..], "JS_SYNTAX line 2"),
        (&[THROWS], "later"),
        (&[BROKEN, THROWS], "later"),
        (&[THROWS, BROKEN], "JS_SYNTAX line 2"),
    ] {
        for restarts in 0..3 {
            let case = format!("{reason}, {} saves, {restarts} restarts", saves.len());
            let mut desk = desk_set();
            let mut panel = Panel::open(&mut desk);
            for source in saves {
                panel.save(&mut desk, source);
            }
            expect(&mut desk, old, Some(reason), &case);
            for _ in 0..restarts {
                restart(&mut desk);
                panel = Panel::open(&mut desk);
                expect(&mut desk, old, Some(reason), &case);
            }
            let broken = *saves.last().unwrap();
            assert_eq!(panel.text(), broken, "{case}");
            assert_eq!(on_file(&desk), broken, "{case}");
            assert_eq!(kept(&desk).as_deref(), Some(FIRST), "{case}");
            assert_eq!(panel.kept_old(&desk), 2, "{case}");

            panel.save(&mut desk, REORDERED);
            expect(&mut desk, new, None, &case);
            assert_eq!(kept(&desk).as_deref(), Some(REORDERED), "{case}");
            restart(&mut desk);
            expect(&mut desk, new, None, &case);
        }
    }
}

/// Edits discarded or a panel closed without saving change nothing, over a
/// working file and over a broken one whose older line draws.
#[test]
fn edits_let_go_change_neither_the_file_nor_the_chart_nor_the_kept_version() {
    let old = (&SET_ON_FLOW[..], &SET_ON_CONTEXT[..]);
    for (source, reason) in [(FIRST, None), (BROKEN, Some("JS_SYNTAX"))] {
        for close in [false, true] {
            let case = format!("{reason:?}, closed: {close}");
            let mut desk = desk_set();
            let mut panel = Panel::open(&mut desk);
            if reason.is_some() {
                panel.save(&mut desk, source);
                restart(&mut desk);
                panel = Panel::open(&mut desk);
            }
            for edits in ["plot(;", REORDERED] {
                panel.write(&mut desk, edits);
                panel.act(&mut desk, ScriptEditorAction::Discard);
                assert_eq!(panel.text(), source, "{case}");
            }
            if close {
                panel.write(&mut desk, "plot(;");
                panel.act(&mut desk, ScriptEditorAction::Discard);
                panel.act(&mut desk, ScriptEditorAction::Close);
                assert!(panel.state.editor().document.is_none());
            }
            panel.check(&mut desk);
            for _ in 0..2 {
                settle(&mut desk);
                expect(&mut desk, old, reason, &case);
                assert_eq!(on_file(&desk), source, "{case}");
                assert_eq!(kept(&desk).as_deref(), Some(FIRST), "{case}");
                restart(&mut desk);
            }
        }
    }
}

/// The file saved by something else over unsaved edits: the charts follow the
/// file, "Load that version" takes it into the panel, and a broken one is
/// never kept.
#[test]
fn the_version_on_file_loaded_over_edits_is_what_the_charts_follow() {
    let old = (&SET_ON_FLOW[..], &SET_ON_CONTEXT[..]);
    for (outside, reason, kept_after) in [
        (BROKEN, Some("JS_SYNTAX"), FIRST),
        (THROWS, Some("later"), FIRST),
        (THROWS_ON_CONTEXT, None, FIRST),
    ] {
        let mut desk = desk_set();
        let mut panel = Panel::open(&mut desk);
        panel.write(&mut desk, "plot(;");
        write_outside(&file(&desk), outside);
        panel.check(&mut desk);
        settle(&mut desk);
        settle(&mut desk);
        assert!(panel.state.editor().saved_elsewhere(), "{outside}");
        panel.act(&mut desk, ScriptEditorAction::Discard);
        panel.check(&mut desk);
        settle(&mut desk);
        assert_eq!(panel.text(), outside);
        assert_eq!(on_file(&desk), outside);
        for _ in 0..2 {
            if reason.is_some() {
                expect(&mut desk, old, reason, outside);
            } else {
                assert!(view(&mut desk, 0, FLOW).stale.is_none());
                assert!(view(&mut desk, 0, CONTEXT).stale.is_some());
            }
            assert_eq!(kept(&desk).as_deref(), Some(kept_after), "{outside}");
            restart(&mut desk);
        }
    }
}

/// A strategy saved with an error stops with that error on every chart, now
/// and after a restart, whatever ran before it; mended, it runs again.
#[test]
fn a_strategy_saved_broken_stops_with_its_error() {
    const STRATEGY: &str = "strategy(\"mine\");\nplot(close[0], \"p\");\n";
    let throws = STRATEGY.to_owned() + "if (close[0] > 0) throw new Error('later');\n";
    for (broken, reason) in [
        ("strategy(\"mine\");\nplot(;\n", "JS_SYNTAX line 2"),
        (&throws, "later"),
    ] {
        for ran_before in [true, false] {
            let case = format!("{reason}, a working strategy before: {ran_before}");
            let mut desk = desk_set();
            let mut panel = Panel::open(&mut desk);
            if ran_before {
                panel.save(&mut desk, STRATEGY);
                assert_eq!(drawn(&mut desk, FLOW), [10.0, 20.0, 30.0], "{case}");
                assert_eq!(kept(&desk), None, "{case}");
            }
            panel.save(&mut desk, broken);
            for _ in 0..2 {
                for side in [FLOW, CONTEXT] {
                    // More history arrives: still no older version.
                    history(&mut desk, side);
                    let shown = view(&mut desk, 0, side);
                    let error = shown.error.as_ref().map(|error| error.message.clone());
                    assert!(
                        error.as_ref().is_some_and(|error| error.contains(reason)),
                        "{case}: {error:?}, stale {:?}",
                        shown.stale
                    );
                    assert_eq!(shown.stale, None, "{case}");
                }
                assert_eq!(panel.kept_old(&desk), 0, "{case}");
                restart(&mut desk);
            }
            let mut panel = Panel::open(&mut desk);
            assert_eq!(panel.text(), broken, "{case}");
            panel.save(&mut desk, STRATEGY);
            assert_eq!(drawn(&mut desk, FLOW), [10.0, 20.0, 30.0], "{case}");
            assert_eq!(kept(&desk), None, "{case}");
        }
    }
}

/// Quitting over a broken unsaved text and answering "Save and close": the
/// app is gone before any chart answers, and the next start has the text on
/// file and the older line drawn stale.
#[test]
fn a_broken_text_saved_while_quitting_draws_the_older_line_at_the_next_start() {
    let old = (&SET_ON_FLOW[..], &SET_ON_CONTEXT[..]);
    let mut desk = desk_set();
    let mut panel = Panel::open(&mut desk);
    let source = BROKEN.to_owned();
    panel.act(&mut desk, ScriptEditorAction::Type { source });
    assert_eq!(panel.state.save_to_quit().len(), 1);
    panel.act(&mut desk, ScriptEditorAction::Save);
    restart(&mut desk);
    assert_eq!(Panel::open(&mut desk).text(), BROKEN);
    expect(&mut desk, old, Some("JS_SYNTAX line 2"), "quit");
    assert_eq!(kept(&desk).as_deref(), Some(FIRST));
}

/// A save that fails on one of two charts: that one keeps the older line, the
/// other moves on, and both find theirs after a restart and a further save.
#[test]
fn a_save_that_fails_on_one_chart_leaves_each_chart_its_own_version() {
    let mut desk = desk_set();
    let mut panel = Panel::open(&mut desk);
    panel.save(&mut desk, THROWS_ON_CONTEXT);
    for _ in 0..2 {
        assert_eq!(drawn(&mut desk, FLOW), REORDERED_ON_FLOW);
        assert_eq!(view(&mut desk, 0, FLOW).stale, None);
        assert_eq!(drawn(&mut desk, CONTEXT), SET_ON_CONTEXT);
        assert!(view(&mut desk, 0, CONTEXT).stale.is_some());
        assert_eq!(panel.kept_old(&desk), 1);
        assert_eq!(kept(&desk).as_deref(), Some(FIRST));
        restart(&mut desk);
        panel = Panel::open(&mut desk);
    }
    panel.save(&mut desk, BROKEN);
    assert_eq!(drawn(&mut desk, FLOW), REORDERED_ON_FLOW);
    assert_eq!(drawn(&mut desk, CONTEXT), SET_ON_CONTEXT);
    assert_eq!(panel.kept_old(&desk), 2);
    assert_eq!(kept(&desk).as_deref(), Some(FIRST));
    panel.save(&mut desk, REORDERED);
    let new = (&REORDERED_ON_FLOW[..], &REORDERED_ON_CONTEXT[..]);
    expect(&mut desk, new, None, "mended");
    assert_eq!(kept(&desk).as_deref(), Some(REORDERED));
}

/// Saved broken from the panel, the chart stops and an armed copy goes on, its
/// state and orders as those of a twin nobody touches.
#[test]
fn an_armed_strategy_does_not_follow_a_broken_save_from_the_panel() {
    use super::super::broken_strategy_tests::Armed;
    for prints in [10, 49, 60] {
        let (mut armed, mut twin) = (Armed::new(), Armed::new());
        for side in [&mut armed, &mut twin] {
            (0..prints).for_each(|_| side.print());
        }
        let mut panel = Panel::open(&mut armed.desk);
        panel.save(&mut armed.desk, "strategy(\"buys\");\nplot(;\n");
        assert!(view(&mut armed.desk, 0, FLOW).error.is_some());
        for print in 0..500 {
            assert_eq!(armed.stands(), twin.stands(), "saved at {prints}, {print}");
            armed.print();
            twin.print();
        }
        assert!(armed.paper().session_trades().len() >= 2);
    }
}

/// The trader's input values of a strategy that stopped follow their names
/// into the version that mends it, whatever its order.
#[test]
fn a_mended_strategy_keeps_the_inputs_the_trader_set_by_name() {
    let strategy = |source: &str| source.replace("indicator(", "strategy(");
    for (case, broken, restarted) in [
        ("mended at once", &[BROKEN][..], false),
        ("after two broken saves", &[BROKEN, THROWS], false),
        ("after a restart", &[BROKEN, THROWS], true),
    ] {
        let mut desk = desk_set();
        let mut panel = Panel::open(&mut desk);
        panel.save(&mut desk, &strategy(FIRST));
        // The charts alone know the order, as after a start.
        desk.runtime.indicators.input_orders = Default::default();
        for source in broken {
            panel.save(&mut desk, &strategy(source));
        }
        if restarted {
            restart(&mut desk);
            panel = Panel::open(&mut desk);
        }
        assert!(view(&mut desk, 0, FLOW).error.is_some(), "{case}");
        panel.save(&mut desk, &strategy(REORDERED));
        let new = (&REORDERED_ON_FLOW[..], &REORDERED_ON_CONTEXT[..]);
        expect(&mut desk, new, None, case);
    }
}
