//! C3-C7: the UI and gateway share source persistence and the reload adapter.
use super::market_windows_tests::viewport_input;
use super::*;
use crate::app::native_windows;
use crate::panel_test_support::TestPass as _;
use quantick_control_handlers::indicator_host::ScriptEditorPort;
use quantick_stores::script_library::{
    ScriptEditorAction as Action, ScriptLibrary, ScriptLibraryPort,
};
use quantick_ui_model::script_editor::Declared;
use quantick_ui_model::script_editor_host::CompileResult;
use quantick_workspace::arrangement::{
    TabId,
    windows::{TransferTarget, WindowId},
};
use std::{cell::RefCell, rc::Rc, time::Duration};

fn editor(app: &QuantickApp) -> &quantick_stores::script_editor::ScriptEditor {
    app.surfaces.script_editor.model_state.editor()
}
fn edit(app: &mut QuantickApp, action: Action) {
    app.indicator_owners().script_editor(action).unwrap();
}
fn replace(app: &mut QuantickApp, source: &str) {
    let source = source.to_owned();
    edit(app, Action::ReplaceSource { source });
}
pub(super) fn editor_frame(app: &mut QuantickApp, elapsed_ms: u64) {
    let now = *(app.surfaces.script_editor.view.epoch).get_or_insert_with(Instant::now)
        + Duration::from_millis(elapsed_ms);
    crate::app::script_editor_wiring::frame(
        &mut app.surfaces,
        &mut app.runtime.indicators,
        &mut app.runtime.tabs,
        app.runtime.workspace.files.layouts_mut(),
        Vec::new(),
        now,
    );
}
pub(super) fn validate_open_editor(app: &mut QuantickApp, at: u64) {
    editor_frame(app, at);
    editor_frame(app, at + 350);
    finish_validation(app, at + 351);
}
fn finish_validation(app: &mut QuantickApp, at: u64) {
    let started = Instant::now();
    while app.surfaces.script_editor.view.compilation.is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "validator completes"
        );
        std::thread::yield_now();
        editor_frame(app, at);
    }
    settle_indicators(app);
}
fn compile_edit(app: &mut QuantickApp, source: &str, at: u64) {
    replace(app, source);
    editor_frame(app, at);
    assert!(
        app.surfaces.script_editor.view.compilation.is_none(),
        "debounce holds compilation"
    );
    editor_frame(app, at + 350);
    finish_validation(app, at + 351);
}

const BASE: &str =
    "indicator(\"Base\");\nconst length = input.int(\"Length\", 9);\nplot(close[0], \"close\");\n";
const MY_AVERAGE: &str = "indicator(\"My average\", { overlay: true });\nconst length = input.int(\"Length\", 2);\nplot(close[0] * length, \"value\");\n";
const CLOSE_LINE: &str = "indicator(\"Line\"); plot(close[0], \"line\");";
const HIGH_LINE: &str = "indicator(\"Line\"); plot(high[0], \"line\");";

/// Click into the source, which reads `text`.
fn focus_source(app: &mut QuantickApp, ctx: &egui::Context, text: &str) {
    run_frame(app, ctx);
    let output = run_frame(app, ctx);
    let position = painted_text_center(&output, text).expect("editable source paints");
    click_sized(app, ctx, TEST_WINDOW, position);
}
/// An indicator titled `title` drawing the expression `value`.
fn drawing(title: &str, value: &str) -> String {
    format!("indicator(\"{title}\", {{ overlay: true }});\nplot({value}, \"value\");\n")
}
/// An indicator drawing `value`, which may read `bar`, the bar's index, and
/// what `inputs` declares.
fn counting(inputs: &str, value: &str) -> String {
    format!(
        "indicator(\"Counting\");\nconst bar = state.bars ?? 0;\nstate.bars = bar + 1;\n\
         {inputs}\nplot({value}, \"value\");\n"
    )
}
/// What `source` declares, as the editor's validation reads it.
fn declared(source: &str) -> Declared {
    let engine = quantick_shell_runtime::scripts::script_runtime();
    let script = quantick_indicators::javascript::JsScript::load(engine, source).unwrap();
    Declared {
        inputs: script.declaration().inputs.clone(),
        strategy: false,
    }
}
fn copy_fixture() -> (
    QuantickApp,
    crate::scratch::ScratchDir,
    mpsc::Receiver<FeedCommand>,
) {
    let (mut app, commands) = app_with_history(40);
    let directory = crate::scratch::ScratchDir::new("source-editor");
    std::fs::write(directory.join("base.js"), BASE).unwrap();
    app.runtime.indicators.script_library = ScriptLibrary::open(&directory);
    let (id, new_id) = ("base.js".to_owned(), "my-ema.js".to_owned());
    edit(&mut app, Action::Open { id: id.clone() });
    edit(&mut app, Action::Copy { id, new_id });
    let index = app
        .runtime
        .indicators
        .script_library
        .entries()
        .iter()
        .position(|entry| entry.name == "my-ema.js")
        .unwrap();
    app.apply_toolbar_action(ToolbarAction::AddScriptIndicator(index));
    settle_indicators(&mut app);
    (app, directory, commands)
}
fn values(app: &QuantickApp) -> Vec<Vec<f64>> {
    app.active_tab().flow_pane.indicators.all()[0]
        .columns
        .clone()
}
fn saved_flow_indicators(
    app: &QuantickApp,
) -> Vec<quantick_stores::indicator_state::SavedIndicator> {
    let layout = app
        .runtime
        .layout_state()
        .pane_layout(app.runtime.tabs.active_id(), PaneSide::Flow);
    app.runtime
        .layout_state()
        .layouts()
        .get(layout)
        .unwrap()
        .indicators
        .clone()
}
fn reopen_serialized_indicators(
    directory: &std::path::Path,
    saved: &[quantick_stores::indicator_state::SavedIndicator],
) -> QuantickApp {
    let encoded = toml::to_string(&saved[0]).unwrap();
    let restored = vec![toml::from_str(&encoded).unwrap()];
    let (mut reopened, _commands) = app_with_history(40);
    reopened.runtime.indicators.script_library = ScriptLibrary::open(directory);
    let tab = reopened.runtime.tabs.active_id();
    reopened
        .layout_adapter()
        .indicator_layout()
        .materialise((tab, PaneSide::Flow), &restored);
    settle_indicators(&mut reopened);
    reopened
}
fn poll_external_reload(app: &mut QuantickApp) {
    let owners: Vec<_> = app
        .runtime
        .indicators
        .registry
        .script_files()
        .iter()
        .map(|(owner, ..)| *owner)
        .collect();
    for owner in owners {
        app.runtime
            .indicators
            .registry
            .observe_script(owner, std::time::SystemTime::UNIX_EPOCH);
    }
    app.runtime.indicators.last_script_poll = Instant::now() - Duration::from_secs(2);
    let runtime = &mut app.runtime;
    quantick_ui_model::script_reload::reload_changed(
        &mut runtime.indicators,
        &mut quantick_ui_model::tab_layout::Tabs(&mut runtime.tabs),
        runtime.workspace.files.layouts(),
        Instant::now(),
    );
    settle_indicators(app);
}

#[test]
fn script_titles_preserve_identity() {
    let (mut app, _commands) = app_with_history(8);
    let directory = crate::scratch::ScratchDir::new("script-titles");
    std::fs::write(directory.join("legacy_signal.JS"), CLOSE_LINE).unwrap();
    app.runtime.indicators.script_library = ScriptLibrary::open(&directory);
    let entries = app.runtime.indicators.script_library.entries();
    let picker = quantick_stores::indicator_picker::Picker::default();
    assert!(
        picker
            .entries(entries)
            .iter()
            .all(|entry| !entry.name.to_ascii_lowercase().ends_with(".js"))
    );
    let index = entries
        .iter()
        .position(|entry| entry.name == "legacy_signal.JS")
        .unwrap();
    app.apply_toolbar_action(ToolbarAction::AddScriptIndicator(index));
    settle_indicators(&mut app);
    let view = &app.active_tab().flow_pane.indicators.all()[0];
    assert_eq!(view.label(), "Line", "the script's own title");
    assert_eq!(view.kind.as_ref(), "script.legacy_signal.JS");
    edit(
        &mut app,
        Action::Open {
            id: "legacy_signal.JS".into(),
        },
    );
    let document = editor(&app).document.as_ref().unwrap();
    assert_eq!(document.id, "legacy_signal.JS");
    assert_eq!(document.title, "legacy signal");
    let saved = saved_flow_indicators(&app);
    let (mut reopened, _commands) = app_with_history(8);
    reopened.runtime.indicators.script_library = ScriptLibrary::open(&directory);
    let tab = reopened.runtime.tabs.active_id();
    reopened
        .layout_adapter()
        .indicator_layout()
        .materialise((tab, PaneSide::Flow), &saved);
    settle_indicators(&mut reopened);
    assert_eq!(
        reopened.active_tab().flow_pane.indicators.all()[0].label(),
        "Line"
    );
    assert_eq!(
        reopened.active_tab().flow_pane.indicators.all()[0]
            .kind
            .as_ref(),
        "script.legacy_signal.JS"
    );
}
#[test]
fn script_editor_live_update() {
    let (mut app, _directory, _commands) = copy_fixture();
    let slot = app.active_tab().flow_pane.indicators.all()[0].slot;
    compile_edit(&mut app, &drawing("Edited average", "close[0] * 2"), 0);
    assert_eq!(app.active_tab().flow_pane.indicators.all().len(), 1);
    assert_eq!(app.active_tab().flow_pane.indicators.all()[0].slot, slot);
    assert_eq!(
        app.active_tab().flow_pane.indicators.all()[0].label(),
        "Edited average"
    );
    let good = values(&app);
    // An older validation result arrives after a new edit. It must never reload.
    let old_revision = editor(&app).revision;
    let document = editor(&app).document.clone().unwrap();
    replace(&mut app, &drawing("Third", "close[0] * 3"));
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    sender
        .send(CompileResult {
            revision: old_revision,
            document,
            error: None,
            declared: Declared::default(),
            found: Default::default(),
        })
        .unwrap();
    app.surfaces.script_editor.view.compilation = Some((old_revision, receiver));
    editor_frame(&mut app, 800);
    settle_indicators(&mut app);
    assert_eq!(values(&app), good);
    editor_frame(&mut app, 1150);
    finish_validation(&mut app, 1151);
    assert_ne!(values(&app), good);
    assert_eq!(app.active_tab().flow_pane.indicators.all()[0].slot, slot);
}
#[test]
fn script_editor_manual_save_waits_for_validation() {
    let (mut app, _directory, _commands) = copy_fixture();
    compile_edit(&mut app, &drawing("Double", "close[0] * 2"), 0);
    let good = values(&app);
    replace(&mut app, &drawing("Unknown", "unknown_value"));
    edit(&mut app, Action::Save);
    replace(&mut app, &drawing("Unknown", "other_unknown_value"));
    app.runtime.indicators.last_script_poll = Instant::now() - Duration::from_secs(2);
    assert!(
        app.runtime
            .indicators
            .poll_script_files(Instant::now())
            .is_empty()
    );
    assert_eq!(values(&app), good);
    editor_frame(&mut app, 1000);
    editor_frame(&mut app, 1350);
    finish_validation(&mut app, 1351);
    assert!(editor(&app).diagnostics.is_some());
    assert_eq!(values(&app), good);
}
#[test]
fn script_library_end_to_end() {
    let (mut app, directory, _commands) = copy_fixture();
    let original =
        ScriptLibraryPort::read(&app.runtime.indicators.script_library, "base.js").unwrap();
    compile_edit(&mut app, MY_AVERAGE, 0);
    let target = app.runtime.indicators.registry.slot_kinds()[0].0;
    let change = quantick_ui_model::indicator_settings::Change::Inputs {
        target,
        values: vec![quantick_indicators::InputValue::Int(4)],
        commit: true,
    };
    (app.indicator_wiring()).apply_indicator_settings_change(change);
    settle_indicators(&mut app);
    let output = values(&app);
    edit(&mut app, Action::Save);
    edit(&mut app, Action::Close);
    let saved = saved_flow_indicators(&app);
    let mut reopened = reopen_serialized_indicators(&directory, &saved);
    edit(
        &mut reopened,
        Action::Open {
            id: "my-ema.js".into(),
        },
    );
    assert_eq!(
        editor(&reopened).document.as_ref().unwrap().source,
        MY_AVERAGE
    );
    assert_eq!(
        reopened.active_tab().flow_pane.indicators.all()[0].label(),
        "My average"
    );
    assert_eq!(values(&reopened), output);
    assert_eq!(
        ScriptLibraryPort::read(&reopened.runtime.indicators.script_library, "base.js").unwrap(),
        original
    );
}

#[test]
fn script_editor_numeric_edits_wait_for_saved_validation_and_published_specs() {
    use quantick_control_wire::script_editor::NumericValue;
    let two = |length: &str, factor: i64| {
        let inputs = format!("{length}\nconst factor = input.int(\"Factor\", {factor});");
        counting(&inputs, "bar * length * factor")
    };
    let base = two("const length = input.int(\"Length\", 9);", 2);
    for declaration in [
        "const length = input.int(\"Period\", 17, { min: 1, max: 30 });",
        "const length = input.float(\"Length\", 17, { min: 1, max: 30 });",
        "const length = input.int(\"Length\", 17, { min: 1, max: 20 });",
    ] {
        let (mut app, _directory, _commands) = copy_fixture();
        compile_edit(&mut app, &base, 0);
        let source = two(declaration, 5);
        replace(&mut app, &source);
        edit(&mut app, Action::Save);
        assert!(
            app.indicator_owners()
                .set_script_numeric_input("my-ema.js", "Factor", NumericValue::Int(4))
                .is_err()
        );
        assert!(
            app.indicator_owners()
                .script_library_state(0, 64)
                .numeric_inputs
                .is_empty()
        );
        let document = editor(&app).document.clone().unwrap();
        let revision = editor(&app).revision;
        let declared = declared(&source);
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        sender
            .send(CompileResult {
                revision,
                document,
                error: None,
                declared,
                found: Default::default(),
            })
            .unwrap();
        app.surfaces.script_editor.view.compilation = Some((revision, receiver));
        editor_frame(&mut app, 500);
        // The reload may have finished on the worker, but publication has not
        // been drained: its old declaration cannot authorize any input edit.
        assert!(
            app.indicator_owners()
                .set_script_numeric_input("my-ema.js", "Factor", NumericValue::Int(4))
                .is_err()
        );
        assert!(
            app.indicator_owners()
                .script_library_state(0, 64)
                .numeric_inputs
                .is_empty()
        );
        settle_indicators(&mut app);
        app.indicator_owners()
            .set_script_numeric_input("my-ema.js", "Factor", NumericValue::Int(4))
            .unwrap();
        settle_indicators(&mut app);
        assert_eq!(
            values(&app)[0][39],
            39.0 * 17.0 * 4.0,
            "the untouched first input adopts its new default"
        );
        assert_eq!(
            app.indicator_owners()
                .script_library_state(0, 64)
                .numeric_inputs[1]
                .value,
            NumericValue::Int(4)
        );
    }
}

#[test]
fn script_editor_initial_and_reopened_source_require_current_validation() {
    use quantick_control_wire::script_editor::NumericValue;
    let (mut app, _directory, _commands) = copy_fixture();
    assert!(
        app.indicator_owners()
            .set_script_numeric_input("my-ema.js", "Length", NumericValue::Int(4))
            .is_err()
    );
    validate_open_editor(&mut app, 0);
    app.indicator_owners()
        .set_script_numeric_input("my-ema.js", "Length", NumericValue::Int(4))
        .unwrap();
    settle_indicators(&mut app);
    let previous_output: Vec<_> = values(&app)
        .into_iter()
        .flatten()
        .map(f64::to_bits)
        .collect();
    let mut external = editor(&app).document.clone().unwrap();
    let factor = "const factor = input.int(\"Factor\", 5, { min: 1, max: 10 });";
    external.source = counting(factor, "bar * factor");
    app.runtime
        .indicators
        .script_library
        .save(&external)
        .unwrap();
    edit(&mut app, Action::Open { id: external.id });
    assert!(
        app.indicator_owners()
            .script_library_state(0, 64)
            .numeric_inputs
            .is_empty()
    );
    assert!(
        app.indicator_owners()
            .set_script_numeric_input("my-ema.js", "Length", NumericValue::Int(3))
            .is_err()
    );
    validate_open_editor(&mut app, 1000);
    assert_eq!(
        values(&app)
            .into_iter()
            .flatten()
            .map(f64::to_bits)
            .collect::<Vec<_>>(),
        previous_output,
        "reading source never publishes a replacement"
    );
    assert!(
        app.indicator_owners()
            .set_script_numeric_input("my-ema.js", "Length", NumericValue::Int(3))
            .is_err()
    );
    poll_external_reload(&mut app);
    app.indicator_owners()
        .set_script_numeric_input("my-ema.js", "Factor", NumericValue::Int(3))
        .unwrap();
    assert_eq!(
        app.indicator_owners()
            .script_library_state(0, 64)
            .numeric_inputs[0]
            .name,
        "Factor"
    );
}

/// C9: the merged window stages still route editor keys and reloads before
/// the chart consumes them, while preserving its layout-owned slot.
#[test]
fn script_editor_survives_workspace_layout_frame_stages() {
    let (mut app, _directory, _commands) = copy_fixture();
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    let tab = app.runtime.tabs.active_id();
    let pane = app.active_tab().flow_pane.id;
    let slot = app.active_tab().flow_pane.indicators.all()[0].slot;
    let layout = app.runtime.layout_state().pane_layout(tab, PaneSide::Flow);
    let id = egui::Id::unique((ctx.viewport_id(), "script_panel"));
    let docked = crate::dock::panel_rect(&ctx, id).expect("the panel drew");
    for maximized in [true, false] {
        app.surfaces.script_editor.model_state.maximized = maximized;
        run_frame(&mut app, &ctx);
    }
    assert_eq!(crate::dock::panel_rect(&ctx, id), Some(docked));
    // On a busy machine the frames above took long enough to start a check.
    finish_validation(&mut app, 0);
    replace(&mut app, &drawing("Frame reload", "close[0] * 3"));
    let now = Instant::now();
    let run = |app: &mut QuantickApp, now| {
        let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|ui| {
                app.draw_frame_stage_test_order(
                    ui,
                    now,
                    &mut quantick_feed::spawn_live,
                    [super::frame::FrameStage::Surfaces],
                )
            });
        });
    };
    run(&mut app, now);
    run(&mut app, now + Duration::from_millis(350));
    let started = Instant::now();
    while app.surfaces.script_editor.view.compilation.is_some() {
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
        run(&mut app, now + Duration::from_millis(351));
    }
    settle_indicators(&mut app);
    assert_eq!(app.runtime.tabs.active_id(), tab);
    assert_eq!(app.active_tab().flow_pane.id, pane);
    assert_eq!(
        app.runtime.layout_state().pane_layout(tab, PaneSide::Flow),
        layout
    );
    let view = &app.active_tab().flow_pane.indicators.all()[0];
    assert_eq!(view.slot, slot);
    assert_eq!(view.label(), "Frame reload");
    assert_eq!(values(&app)[0][39], 300.0);
}

#[test]
fn script_editor_rejected_paste_restores_visible_buffer_and_external_open_refreshes_it() {
    let (mut app, _directory, _commands) = copy_fixture();
    compile_edit(&mut app, CLOSE_LINE, 0);
    let ctx = egui::Context::default();
    focus_source(&mut app, &ctx, CLOSE_LINE);
    let revision = editor(&app).revision;
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![
            key_press_with(egui::Key::A, egui::Modifiers::COMMAND),
            egui::Event::Paste("x".repeat(quantick_stores::script_library::MAX_SOURCE_BYTES + 1)),
        ],
    );
    assert_eq!(editor(&app).revision, revision);
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("source exceeds 256 KiB"),
        "source paste must reach the host refusal; focus: {:?}",
        ctx.memory(|memory| memory.focused())
    );
    // The new toast Area needs a layout pass before its text paints.
    run_frame(&mut app, &ctx);
    let output = run_frame(&mut app, &ctx);
    assert!(
        painted_text_center(&output, CLOSE_LINE).is_some(),
        "rejected edit reverts even without a revision change"
    );
    assert!(
        painted_text(&output)
            .iter()
            .any(|text| text.contains("source exceeds 256 KiB")),
        "real ReplaceSource refusal reached the toast"
    );
    let mut document = editor(&app).document.clone().unwrap();
    document.source = HIGH_LINE.into();
    app.runtime
        .indicators
        .script_library
        .save(&document)
        .unwrap();
    edit(&mut app, Action::Open { id: document.id });
    let output = run_frame(&mut app, &ctx);
    assert!(painted_text_center(&output, HIGH_LINE).is_some());
    assert!(painted_text_center(&output, CLOSE_LINE).is_none());
}

/// A held Shift or Ctrl is no keystroke: the editor stays open and keeps the keys.
#[test]
fn script_editor_stays_open_and_typing_under_held_shift_and_ctrl() {
    let (mut app, _directory, _commands) = copy_fixture();
    compile_edit(&mut app, CLOSE_LINE, 0);
    let ctx = egui::Context::default();
    focus_source(&mut app, &ctx, CLOSE_LINE);
    hold_shift_then_ctrl(&mut app, &ctx);
    assert!(
        editor(&app).document.is_some(),
        "a held modifier closed the editor"
    );
    run_frame_with_events(&mut app, &ctx, vec![egui::Event::Text("qz".into())]);
    let output = run_frame(&mut app, &ctx);
    assert!(
        painted_text(&output).iter().any(|text| text.contains("qz")),
        "typing after the held modifiers still reaches the source"
    );
}

/// The editor's own keys reach the source in the order typed, a key a step of
/// undo, with the focus kept and nothing written.
#[test]
fn script_editor_routes_its_editing_keys_and_never_saves_typing() {
    let (mut app, directory, _commands) = copy_fixture();
    let written = "plot(close[0]) // (";
    compile_edit(&mut app, written, 0);
    let ctx = egui::Context::default();
    focus_source(&mut app, &ctx, written);
    // egui keeps Tab for a field from the pass after it got the focus.
    run_frame(&mut app, &ctx);
    let focused = ctx.memory(|memory| memory.focused());
    let key = |key| key_press_with(key, egui::Modifiers::NONE);
    let undo = key_press_with(egui::Key::Z, egui::Modifiers::COMMAND);
    let typed = egui::Event::Text("a".into());
    let mixed = vec![
        key(egui::Key::End),
        key(egui::Key::Enter),
        typed,
        key(egui::Key::Tab),
    ];
    let other = key_press_with(egui::Key::Tab, egui::Modifiers::COMMAND);
    for (events, added) in [(mixed, "\n    a   "), (vec![undo, other], "\n    a")] {
        run_frame_with_events(&mut app, &ctx, events);
        run_frame(&mut app, &ctx);
        run_frame(&mut app, &ctx);
        assert_eq!(editor(&app).text(), format!("{written}{added}"));
    }
    assert_eq!(ctx.memory(|memory| memory.focused()), focused);
    editor_frame(&mut app, 60_000);
    editor_frame(&mut app, 60_350);
    finish_validation(&mut app, 60_351);
    let on_file = std::fs::read_to_string(directory.join("my-ema.js")).unwrap();
    assert_eq!(on_file, written);
}

pub(super) fn ask_to_switch(app: &mut QuantickApp) {
    let (symbol, workspace, target) = ("S".into(), "A".into(), "B".into());
    let question = quantick_session::switch_prompt::SwitchQuestion {
        tab: app.runtime.tabs.active_id(),
        symbol,
        workspace,
        target,
        changes: vec![],
        saving: Default::default(),
        followers: vec![],
    };
    app.chrome.window_menu.tab_workspace.switch.ask(question);
}

fn ask_to_close(app: &mut QuantickApp) {
    let close = &mut app.chrome.window_menu.tab_workspace.close;
    let question = |tab| quantick_session::close_queue::CloseQuestion {
        tab,
        symbol: "S".into(),
        workspace: "A".into(),
        changes: vec![],
        saving: Default::default(),
        followers: vec![],
    };
    close.request(
        quantick_session::close_queue::CloseScope::App,
        [app.runtime.tabs.active_id()],
    );
    close.next(|tab| Some(question(tab)));
}

/// The journal's trading and window events, each with the side it asked for.
fn fired(app: &QuantickApp) -> Vec<String> {
    let journal = app.control.control_access.as_ref().unwrap().journal();
    let events = journal.read(1, 256, 1 << 20).events.into_iter();
    let ours = events.filter(|event| {
        let kind = event.kind.as_str();
        kind.starts_with("trade.") || kind.starts_with("window.")
    });
    let named = ours.map(|event| {
        let side = event.payload["asked"]["side"].as_str().unwrap_or_default();
        format!("{} {side}", event.kind.as_str())
    });
    named.collect()
}

/// Each trading key is one command, the same with no prompt up, under the switch
/// prompt and under a close that asks about a tab. From a focused source only
/// the kill switch fires, and no key edits it; none fires from the prompt's own
/// Enter and Esc.
#[test]
fn the_trading_keys_fire_the_same_under_a_close_or_switch_prompt() {
    let shift = egui::Modifiers::SHIFT;
    // Shift+X cancels the queued buy; a print fills the sell, so Shift+R has
    // a position to reverse.
    let keys = [
        (egui::Key::B, shift, "trade.order.placed buy"),
        (egui::Key::X, shift, "trade.order.cancelled_all "),
        (egui::Key::S, shift, "trade.order.placed sell"),
        (egui::Key::R, shift, "trade.position.reversed "),
        (egui::Key::F, shift, "trade.position.flattened "),
        (
            egui::Key::K,
            shift | egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
            "trade.kill.tripped ",
        ),
    ];
    for (prompt, focused) in (0..3).flat_map(|prompt| [(prompt, false), (prompt, true)]) {
        let (mut app, _directory, _commands) = copy_fixture();
        compile_edit(&mut app, CLOSE_LINE, 0);
        let ctx = egui::Context::default();
        run_frame(&mut app, &ctx);
        if focused {
            focus_source(&mut app, &ctx, CLOSE_LINE);
        }
        match prompt {
            1 => ask_to_switch(&mut app),
            2 => ask_to_close(&mut app),
            _ => {}
        }
        let (mut expected, mut id, draft) = (Vec::new(), 1_000_000, editor(&app).text());
        for (key, held, command) in keys {
            assert_eq!(app.chrome.window_menu.tab_workspace.asking(), prompt > 0);
            run_frame_with_events(&mut app, &ctx, vec![key_press_with(key, held)]);
            run_frame(&mut app, &ctx);
            if key == egui::Key::S {
                super::paper_trading_tests::print(&mut app, &mut id, "100");
            }
            let kill = key == egui::Key::K;
            expected.extend((!focused || kill).then(|| command.to_owned()));
            assert_eq!(fired(&app), expected, "prompt {prompt}, focused {focused}");
            assert_eq!(editor(&app).text(), draft, "{key:?} reached the source");
        }
        for key in [egui::Key::Escape, egui::Key::Enter] {
            run_frame_with_events(&mut app, &ctx, vec![key_press(key)]);
        }
        assert_eq!(fired(&app), expected, "prompt {prompt}, focused {focused}");
    }
}

/// The close and the switch prompt own the keyboard, though the source keeps
/// the focus: no key edits it or starts Run, and only Enter and Esc answer.
#[test]
fn no_key_reaches_the_source_behind_a_close_or_switch_prompt() {
    let (mut app, directory, _commands) = copy_fixture();
    compile_edit(&mut app, CLOSE_LINE, 0);
    let ctx = egui::Context::default();
    focus_source(&mut app, &ctx, CLOSE_LINE);
    let text = |text: &str| egui::Event::Text(text.into());
    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::End), text(" ")]);
    let draft = editor(&app).text();
    let source = ctx.memory(|memory| memory.focused()).unwrap();
    let on_file = || std::fs::read_to_string(directory.join("my-ema.js")).unwrap();
    let ctrl = |key| key_press_with(key, egui::Modifiers::COMMAND);
    for (switch, answer) in [(true, egui::Key::Escape), (false, egui::Key::Enter)] {
        // egui drops the focus on Esc.
        ctx.memory_mut(|memory| memory.request_focus(source));
        run_frame(&mut app, &ctx);
        if switch {
            ask_to_switch(&mut app);
        } else {
            close_requested_frame(&mut app, &ctx);
        }
        for event in [
            text("q"),
            text("}"),
            key_press(egui::Key::Tab),
            key_press(egui::Key::Backspace),
            ctrl(egui::Key::Slash),
            ctrl(egui::Key::Enter),
            ctrl(egui::Key::Z),
            ctrl(egui::Key::Comma),
            egui::Event::Paste("p".into()),
        ] {
            let name = format!("switch {switch}: {event:?}");
            run_frame_with_events(&mut app, &ctx, vec![event]);
            assert_eq!(editor(&app).text(), draft, "{name}");
            assert_eq!(on_file(), CLOSE_LINE, "{name}: no Run");
            assert!(app.chrome.window_menu.tab_workspace.asking(), "{name}");
        }
        assert!(ctx.memory(|memory| memory.has_focus(source)));
        run_frame_with_events(&mut app, &ctx, vec![key_press(answer)]);
        assert!(!app.chrome.window_menu.tab_workspace.asking());
        assert_eq!(editor(&app).text(), draft);
        assert_eq!(on_file() == draft, !switch, "Enter saves, Esc does not");
    }
}

/// The window's close asks while the panel holds edits. Its save goes through
/// the check Run makes: one refused keeps the app and shows why. One something
/// else made while the prompt was up leaves nothing to save, and the app goes.
#[test]
fn closing_the_window_asks_about_unsaved_script_edits() {
    for by_other in [false, true] {
        let (mut app, directory, _commands) = copy_fixture();
        validate_open_editor(&mut app, 0);
        let ctx = egui::Context::default();
        let prompt = |app: &QuantickApp| {
            let queue = &app.chrome.window_menu.tab_workspace.close;
            quantick_control_handlers::workspace_book::close_prompt(queue)
        };
        let on_file = || std::fs::read_to_string(directory.join("my-ema.js")).unwrap();
        let written = on_file();
        let refused = "indicator(\"Line\"); plot(missing);";
        for (source, answer, saved) in [
            (CLOSE_LINE, egui::Key::Escape, false),
            (refused, egui::Key::Enter, false),
            (HIGH_LINE, egui::Key::Enter, true),
        ] {
            let typed = source.to_owned();
            edit(&mut app, Action::Type { source: typed });
            close_requested_frame(&mut app, &ctx);
            assert!(prompt(&app).unwrap().body.starts_with("my-ema.js"));
            if saved && by_other {
                edit(&mut app, Action::Save);
            }
            let output = run_frame_with_events(&mut app, &ctx, vec![key_press(answer)]);
            let mut windows = output.viewport_output.values();
            let closed = windows.any(|w| w.commands.contains(&egui::ViewportCommand::Close));
            assert_eq!(closed, saved, "{source}");
            assert_eq!(on_file(), if saved { source } else { &written });
            let refused = prompt(&app).map(|prompt| prompt.note.unwrap());
            let asks_again = answer == egui::Key::Enter && !saved;
            assert_eq!(refused.is_some(), asks_again, "{source}: {refused:?}");
            run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Escape)]);
        }
    }
}

/// What the open panel painted that can take the focus, found by walking the
/// last pass, so that a control added later is covered.
fn panel_stops(ctx: &egui::Context) -> Vec<(egui::Id, egui::Rect)> {
    let id = egui::Id::unique((ctx.viewport_id(), "script_panel"));
    let panel = crate::dock::panel_rect(ctx, id).expect("the panel is laid out");
    ctx.viewport(|last| {
        let widgets = last.prev_pass.widgets.layers().flat_map(|(_, all)| all);
        let stops = widgets.filter(|widget| widget.enabled && widget.sense.is_focusable());
        let inside = stops.filter(|widget| panel.contains(widget.rect.center()));
        inside.map(|widget| (widget.id, widget.rect)).collect()
    })
}
/// The panel's control that paints `text`.
fn control(app: &mut QuantickApp, ctx: &egui::Context, text: &str) -> egui::Id {
    let texts = crate::paint_test_support::painted_texts_at(&run_frame(app, ctx));
    let stops = panel_stops(ctx);
    let named = texts.iter().filter(|(painted, _)| painted == text);
    let mut under = named.filter_map(|(_, at)| stops.iter().rfind(|(_, rect)| rect.contains(*at)));
    under
        .next()
        .unwrap_or_else(|| panic!("{text} takes the focus"))
        .0
}
/// Unsaved edits that do not compile, so that the panel shows every control.
fn show_every_control(app: &mut QuantickApp, ctx: &egui::Context) {
    run_frame(app, ctx);
    let source = "indicator(\"Line\"); plot(missing);".to_owned();
    edit(app, Action::Type { source });
    validate_open_editor(app, 0);
    run_frame(app, ctx);
}
fn run_button() -> String {
    format!("{} Run", egui_phosphor::regular::PLAY)
}

/// Ctrl as Windows reports it, which both kinds of binding match.
fn held_ctrl() -> egui::Modifiers {
    egui::Modifiers::CTRL | egui::Modifiers::COMMAND
}

/// With the focus on anything in the panel, its resize edge included, no
/// shortcut of the app fires but the kill switch.
#[test]
fn only_the_kill_switch_fires_while_a_control_of_the_panel_has_the_keyboard() {
    let ctx = egui::Context::default();
    let (mut app, _directory, _commands) = copy_fixture();
    show_every_control(&mut app, &ctx);
    let stops = panel_stops(&ctx);
    let widen = egui_phosphor::regular::CORNERS_OUT;
    for text in [&run_button(), widen, "×", "Discard edits", "Make a copy"] {
        control(&mut app, &ctx, text);
    }
    assert!(
        stops.len() > 6,
        "the source and a problem row too: {stops:?}"
    );
    let (shift, ctrl) = (egui::Modifiers::SHIFT, held_ctrl());
    let quiet = [
        (egui::Key::B, shift),
        (egui::Key::S, shift),
        (egui::Key::R, shift),
        (egui::Key::F, shift),
        (egui::Key::X, shift),
        (egui::Key::R, ctrl),
        (egui::Key::L, ctrl),
        (egui::Key::W, ctrl),
        (egui::Key::Num1, ctrl),
    ];
    let kill = (egui::Key::K, ctrl | shift);
    let every = |keys: &[(egui::Key, egui::Modifiers)]| {
        let pairs = keys
            .iter()
            .flat_map(|key| stops.iter().map(move |stop| (*key, *stop)));
        pairs.collect::<Vec<_>>()
    };
    let mut expected = fired(&app);
    for ((key, held), (id, rect)) in every(&quiet).into_iter().chain(every(&[kill])) {
        let name = format!("{key:?} {held:?} on the control at {rect:?}");
        ctx.memory_mut(|memory| memory.request_focus(id));
        run_frame(&mut app, &ctx);
        run_frame_with_events(&mut app, &ctx, vec![key_press_with(key, held)]);
        run_frame(&mut app, &ctx);
        expected.extend(((key, held) == kill).then(|| "trade.kill.tripped ".to_owned()));
        assert_eq!(fired(&app), expected, "{name}");
        assert!(!app.chrome.title_bar.surface.is_home(), "{name}");
        assert!(!app.chrome.window_menu.tab_workspace.asking(), "{name}");
        assert!(ctx.memory(|memory| memory.has_focus(id)), "{name}");
    }
}

/// A focused control still answers its own keys, and the app's shortcuts,
/// orders among them, are back once the focus leaves the panel or it closes.
#[test]
fn the_shortcuts_are_back_once_the_panel_lets_the_keyboard_go() {
    let shift = egui::Modifiers::SHIFT;
    let ctrl = held_ctrl();
    let toggled = "window.surface.acted ";
    for leaving in [
        "Esc",
        "a click on the chart",
        "the close button",
        "a field outside",
    ] {
        let ctx = egui::Context::default();
        let (mut app, _directory, _commands) = copy_fixture();
        show_every_control(&mut app, &ctx);
        let focus = |app: &mut QuantickApp, id| {
            ctx.memory_mut(|memory| memory.request_focus(id));
            run_frame(app, &ctx);
        };
        let widen = control(&mut app, &ctx, egui_phosphor::regular::CORNERS_OUT);
        focus(&mut app, widen);
        run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Space)]);
        assert!(
            app.surfaces.script_editor.model_state.maximized,
            "Space presses it"
        );
        let narrow = control(&mut app, &ctx, egui_phosphor::regular::CORNERS_IN);
        focus(&mut app, narrow);
        run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Tab)]);
        let run = control(&mut app, &ctx, &run_button());
        assert!(ctx.memory(|memory| memory.has_focus(run)), "Tab moves on");
        app.surfaces.script_editor.model_state.maximized = false;
        let run = control(&mut app, &ctx, &run_button());
        focus(&mut app, run);
        let mut expected = fired(&app);
        match leaving {
            "Esc" => {
                let tool = Tool::Drawing(drawing_tool("rectangle"));
                app.surfaces.toolrail.arm(tool);
                // The first Esc is the panel's; the next one puts the tool down.
                for left in [tool, Tool::Pointer] {
                    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Escape)]);
                    run_frame(&mut app, &ctx);
                    assert_eq!(app.surfaces.toolrail.tool(), left);
                    assert!(ctx.memory(|memory| memory.focused().is_none()));
                }
            }
            "a click on the chart" => {
                click_sized(&mut app, &ctx, TEST_WINDOW, egui::pos2(400.0, 400.0));
            }
            "the close button" => {
                // Unsaved edits refuse the close, so Enter discards them first.
                for button in ["Discard edits", "×"] {
                    let button = control(&mut app, &ctx, button);
                    focus(&mut app, button);
                    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Enter)]);
                    if editor(&app).document.is_some() {
                        validate_open_editor(&mut app, 60_000);
                    }
                }
                assert!(editor(&app).document.is_none(), "Enter presses the button");
            }
            _ => {
                let inside = panel_stops(&ctx);
                let outside = ctx.viewport(|last| {
                    let mut all = last.prev_pass.widgets.layers().flat_map(|(_, all)| all);
                    let free = |id| inside.iter().all(|(stop, _)| *stop != id);
                    all.find(|w| w.enabled && w.sense.is_focusable() && free(w.id))
                        .map(|widget| widget.id)
                });
                focus(&mut app, outside.expect("a control outside the panel"));
            }
        }
        run_frame(&mut app, &ctx);
        // The chart reads no order key while any widget holds the focus.
        let order = leaving != "a field outside";
        for (key, held, event) in [
            (
                egui::Key::B,
                shift,
                order.then_some("trade.order.placed buy"),
            ),
            (
                egui::Key::S,
                shift,
                order.then_some("trade.order.placed sell"),
            ),
            (egui::Key::L, ctrl, Some(toggled)),
        ] {
            run_frame_with_events(&mut app, &ctx, vec![key_press_with(key, held)]);
            run_frame(&mut app, &ctx);
            expected.extend(event.map(str::to_owned));
            assert_eq!(fired(&app), expected, "{key:?} after {leaving}");
        }
    }
}

/// The app with the panel open in two market windows, each with its own tab.
/// The second paints inside the first one's pass, as the desktop shell runs it.
struct TwoWindows {
    app: QuantickApp,
    ctx: egui::Context,
    windows: [WindowId; 2],
    child: Rc<RefCell<(Sent, Option<Painted>)>>,
    directory: crate::scratch::ScratchDir,
    _feeds: (mpsc::Receiver<FeedCommand>, TabEnds),
}
/// What reaches one window: whether it is the desktop's focused one, its events
/// and the control to give the focus.
type Sent = (bool, Vec<egui::Event>, Option<egui::Id>);
/// What one window's pass left: its paint, the panel's controls and its focus.
struct Painted {
    output: egui::FullOutput,
    stops: Vec<(egui::Id, egui::Rect)>,
    focused: Option<egui::Id>,
}
fn paint_window(
    ctx: &egui::Context,
    window: WindowId,
    (active, events, focus): Sent,
    mut paint: impl FnMut(&mut egui::Ui),
) -> Painted {
    let mut input = viewport_input(window, 1.0, egui::Pos2::ZERO, events);
    for info in input.viewports.values_mut() {
        info.focused = Some(active);
    }
    let (mut stops, mut focused) = (vec![], None);
    let output = ctx.test_pass(input, |ctx| {
        // What the last pass laid out, once there was one.
        if ctx.cumulative_pass_nr() > 1 {
            stops = panel_stops(ctx);
        }
        if let Some(id) = focus {
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
        ctx.root_ui(&mut paint);
        focused = ctx.memory(|memory| memory.focused());
    });
    Painted {
        output,
        stops,
        focused,
    }
}
impl TwoWindows {
    fn new(source: &str) -> Self {
        let ctx = egui::Context::default();
        let (mut app, directory, commands) = copy_fixture();
        compile_edit(&mut app, source, 0);
        let other = open_second_tab(&mut app, &ctx, "ETHUSDT");
        let moved = TabId(app.runtime.tabs.id_at(1));
        let tabs = &mut app.runtime.tabs;
        let second = tabs.transfer_tab(moved, TransferTarget::NewWindow, 0);
        let second = second.unwrap().destination;
        let child = Rc::<RefCell<(Sent, Option<Painted>)>>::default();
        let shared = Rc::clone(&child);
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let sent = std::mem::take(&mut shared.borrow_mut().0);
            let painted = paint_window(ctx, second, sent, |ui| (viewport.viewport_ui_cb)(ui));
            shared.borrow_mut().1 = Some(painted);
        });
        let mut two = Self {
            app,
            ctx,
            windows: [WindowId::ROOT, second],
            child,
            directory,
            _feeds: (commands, other),
        };
        for _ in 0..3 {
            two.frame(0, vec![], None);
        }
        two
    }
    /// One frame of the app, which paints both windows: `events` reach window
    /// `at` alone, where `focus` takes the keyboard. What `at` painted.
    fn frame(&mut self, at: usize, events: Vec<egui::Event>, focus: Option<egui::Id>) -> Painted {
        let mut sent = [Sent::default(), Sent::default()];
        sent[at] = (true, events, focus);
        let [root, child] = sent;
        self.child.borrow_mut().0 = child;
        let (app, now) = (&mut self.app, frame_instant(&self.ctx));
        let root = paint_window(&self.ctx, WindowId::ROOT, root, |ui| {
            app.draw_frame(ui, now)
        });
        let child = self.child.borrow_mut().1.take();
        if at == 0 {
            root
        } else {
            child.expect("the second window paints")
        }
    }
    /// The panel's control in window `at` that paints `text`.
    fn control(&mut self, at: usize, text: &str) -> egui::Id {
        let painted = self.frame(at, vec![], None);
        let point = painted_text_center(&painted.output, text).expect("the panel paints it");
        let under = painted.stops.iter().rfind(|(_, rect)| rect.contains(point));
        under.unwrap_or_else(|| panic!("{text} takes the focus")).0
    }
    /// Window `at` shows the home surface.
    fn is_home(&mut self, at: usize) -> bool {
        native_windows::present(&mut self.app, self.windows[at]);
        self.app.chrome.title_bar.surface.is_home()
    }
}

/// Whichever of two windows has the keyboard, any focused control of its panel
/// keeps every shortcut of the app out but the kill switch. The other window,
/// where nothing is focused, answers them as before.
#[test]
fn a_focused_panel_keeps_shortcuts_out_with_two_windows_open() {
    let (shift, ctrl) = (egui::Modifiers::SHIFT, held_ctrl());
    let quiet = [
        (egui::Key::B, shift),
        (egui::Key::S, shift),
        (egui::Key::R, shift),
        (egui::Key::F, shift),
        (egui::Key::X, shift),
        (egui::Key::R, ctrl),
        (egui::Key::L, ctrl),
        (egui::Key::Num1, ctrl),
    ];
    let kill = (egui::Key::K, ctrl | shift);
    for at in [0, 1] {
        let mut two = TwoWindows::new("indicator(\"Line\"); plot(missing);");
        let stops = two.frame(at, vec![], None).stops;
        assert!(stops.len() > 5, "the source and the buttons: {stops:?}");
        let mut expected = fired(&two.app);
        for (id, rect) in stops {
            for (key, held) in quiet.into_iter().chain([kill]) {
                let name = format!("window {at}: {key:?} {held:?} on the control at {rect:?}");
                two.frame(at, vec![], Some(id));
                let painted = two.frame(at, vec![key_press_with(key, held)], None);
                assert_eq!(painted.focused, Some(id), "{name}");
                two.frame(at, vec![], None);
                expected.extend(((key, held) == kill).then(|| "trade.kill.tripped ".to_owned()));
                assert_eq!(fired(&two.app), expected, "{name}");
                assert!(!two.is_home(at), "{name}");
            }
        }
    }
    for at in [0, 1] {
        let mut two = TwoWindows::new(CLOSE_LINE);
        let source = two.control(1 - at, CLOSE_LINE);
        two.frame(1 - at, vec![], Some(source));
        let mut expected = fired(&two.app);
        for (key, held, event) in [
            (egui::Key::B, shift, "trade.order.placed buy"),
            (egui::Key::S, shift, "trade.order.placed sell"),
            (egui::Key::L, ctrl, "window.surface.acted "),
        ] {
            two.frame(at, vec![key_press_with(key, held)], None);
            two.frame(at, vec![], None);
            expected.push(event.to_owned());
            assert_eq!(fired(&two.app), expected, "window {at}: {key:?}");
        }
        two.frame(at, vec![key_press_with(egui::Key::Num1, ctrl)], None);
        assert!(two.is_home(at) && !two.is_home(1 - at), "window {at}");
    }
}

/// With two windows open the source answers its own keys in the one that has
/// the focus, in the order typed, and Ctrl+Enter runs it.
#[test]
fn the_source_answers_its_own_keys_with_two_windows_open() {
    let written = "plot(close[0]) // (";
    for at in [0, 1] {
        let mut two = TwoWindows::new(written);
        let source = two.control(at, written);
        // egui keeps Tab for a field from the pass after it got the focus.
        for _ in 0..2 {
            two.frame(at, vec![], Some(source));
        }
        let typed = vec![
            key_press(egui::Key::End),
            key_press(egui::Key::Enter),
            egui::Event::Text("a".into()),
            key_press(egui::Key::Tab),
        ];
        two.frame(at, typed, None);
        two.frame(at, vec![], None);
        let painted = two.frame(at, vec![], None);
        assert_eq!(painted.focused, Some(source), "window {at}");
        let text = format!("{written}\n    a   ");
        assert_eq!(editor(&two.app).text(), text, "window {at}");
        let source = HIGH_LINE.to_owned();
        edit(&mut two.app, Action::Type { source });
        validate_open_editor(&mut two.app, 60_000);
        two.frame(at, vec![], None);
        let run = key_press_with(egui::Key::Enter, held_ctrl());
        two.frame(at, vec![run], None);
        let on_file = std::fs::read_to_string(two.directory.join("my-ema.js")).unwrap();
        assert_eq!(on_file, HIGH_LINE, "window {at}: Ctrl+Enter runs");
    }
}

/// A problem clicked in one window is selected there, not in the next window
/// to paint.
#[test]
fn a_clicked_problem_is_selected_in_its_own_window() {
    for at in [0, 1] {
        let mut two = TwoWindows::new("indicator(\"Line\"); plot(missing);");
        let rows = two.app.surfaces.script_editor.model_state.problems().rows();
        let row = rows[0].text.clone();
        let source = two.control(at, "indicator(\"Line\"); plot(missing);");
        let painted = two.frame(at, vec![], None);
        let point = painted_text_center(&painted.output, &row).expect("the problem paints");
        for pressed in [true, false] {
            two.frame(at, press_at(point, pressed), None);
        }
        assert_eq!(two.frame(1 - at, vec![], None).focused, None, "window {at}");
        let focused = two.frame(at, vec![], None).focused;
        assert_eq!(focused, Some(source), "window {at}");
    }
}

/// A window that closes with its panel focused leaves nothing behind: the panel
/// forgets it, and the shortcuts work in the window that stays.
#[test]
fn a_closed_window_leaves_no_hold_on_the_keyboard() {
    let mut two = TwoWindows::new(CLOSE_LINE);
    let source = two.control(1, CLOSE_LINE);
    two.frame(1, vec![], Some(source));
    let remembered = |two: &TwoWindows| {
        let known = &two.app.surfaces.script_editor.view.windows;
        two.windows
            .map(|window| known.contains_key(&native_windows::viewport(window)))
    };
    assert_eq!(remembered(&two), [true, true]);
    two.app.runtime.tabs.close_window(two.windows[1]).unwrap();
    run_frame(&mut two.app, &two.ctx);
    assert_eq!(remembered(&two), [true, false]);
    let mut expected = fired(&two.app);
    let buy = key_press_with(egui::Key::B, egui::Modifiers::SHIFT);
    run_frame_with_events(&mut two.app, &two.ctx, vec![buy]);
    run_frame(&mut two.app, &two.ctx);
    expected.push("trade.order.placed buy".to_owned());
    assert_eq!(fired(&two.app), expected);
}
