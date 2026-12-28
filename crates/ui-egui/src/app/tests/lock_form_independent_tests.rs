//! Throwaway: the lock input form painted by the whole app, on the real engine.

use egui_kittest::kittest::Queryable as _;
use quantick_control_wire::local_invoke::ActionOrigin;
use quantick_indicators::InputValue;
use quantick_ui_model::lock_inputs_form::{EVERY_ASSET, HEADING, LockInputsForm};
use serde_json::json;

use super::*;

const CALL: &str = "trade.lock.script.inputs.open";

fn lock(inputs: &str) -> String {
    format!("lock(\"Tested\", {{}}, () => null);\n{inputs}")
}

fn call(app: &mut QuantickApp, script: &str) -> serde_json::Value {
    let input = json!({ "script": script });
    (app.control_action(CALL, 1, ActionOrigin::Human, input)).expect("the trader's grant")
}

fn watch(app: &mut QuantickApp, script: &str, text: &str) {
    let locks = &mut app.runtime.watched_locks;
    if let Err(error) = locks.watch(script, text, false) {
        panic!("{error}\n{text}");
    }
}

fn opened(inputs: &str, size: egui::Vec2) -> AppHarness {
    let (mut app, _commands) = app_with_history(4);
    watch(&mut app, "t.js", &lock(inputs));
    app.runtime.watched_locks.trades("OTHER");
    assert_eq!(call(&mut app, "t.js")["changed"], true);
    let mut h = app_harness(app, size);
    h.run_steps(5);
    h
}

fn form(h: &AppHarness) -> &LockInputsForm {
    h.state().runtime.lock_inputs.as_ref().expect("open")
}

fn kept(h: &AppHarness, at: usize) -> InputValue {
    h.state().runtime.watched_locks.watch.locks()[0]
        .inputs
        .common[at]
        .clone()
}

fn window(h: &AppHarness) -> egui::Rect {
    let id = egui::Id::unique("lock-inputs");
    h.ctx
        .memory(|memory| memory.area_rect(id))
        .expect("painted")
}

/// What is painted inside the form.
fn texts(h: &AppHarness) -> Vec<(String, egui::Pos2)> {
    let rect = window(h);
    let mut all = painted_texts_at(h.output());
    all.retain(|(_, at)| rect.contains(*at));
    all
}

fn place(h: &AppHarness, wanted: &str) -> egui::Pos2 {
    let all = texts(h);
    let found = all.iter().rev().find(|(text, _)| text == wanted);
    found
        .unwrap_or_else(|| panic!("no {wanted:?} in {all:?}"))
        .1
}

fn press(h: &mut AppHarness, wanted: &str) {
    let at = place(h, wanted);
    click_at(h, at);
    h.run_steps(2);
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    [true, false]
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        })
        .to_vec()
}

fn type_in(h: &mut AppHarness, at: egui::Pos2, text: &str) {
    click_at(h, at);
    h.run_steps(2);
    step_with(
        h,
        [
            vec![egui::Event::Text(text.to_owned())],
            vec![],
            key(egui::Key::Enter),
        ],
    );
    h.run_steps(2);
}

/// What the window says, without its clocks and prices.
fn words(h: &AppHarness) -> Vec<String> {
    let mut all = painted_text(h.output());
    all.retain(|text| !text.contains(|c: char| c.is_ascii_digit()));
    all
}

const KINDS: &str = r##"input.int("Points held", 4321, { key: "n", unit: "ptsu", hint: "Sum of the points.", looser: "up", perAsset: true });
input.float("Ratio", 2.25, { key: "x", min: 0, unit: "timesu" });
input.bool("Switch", true, { key: "on" });
input.string("Word", "wordzero", { key: "word" });
input.color("Ink", "#11223344", { key: "ink" });
input.time("From hour", "09:30", { key: "from" });
input.int("Band: low", 11, { key: "low", min: 0, max: 100, unit: "%" });"##;

#[test]
fn the_call_opens_it_without_the_tab_and_sets_nothing() {
    let (mut app, _commands) = app_with_history(4);
    watch(&mut app, "t.js", &lock(KINDS));
    watch(&mut app, "none.js", "lock(\"None\", {}, () => null);");
    for none in ["none.js", "gone.js"] {
        assert_eq!(call(&mut app, none)["changed"], false, "{none}");
        assert!(app.runtime.lock_inputs.is_none());
    }
    app.surfaces.dock.open_tab(DockTab::Trading);
    assert_eq!(call(&mut app, "t.js")["changed"], true);
    assert_eq!(call(&mut app, "t.js")["changed"], false, "open already");
    let mut h = app_harness(app, TEST_WINDOW);
    h.run_steps(4);
    let all = texts(&h);
    for wanted in [
        "Settings — Tested",
        "Points held",
        "4321",
        "ptsu",
        "Ratio",
        "2.25",
        "timesu",
        "Switch",
        "Word",
        "wordzero",
        "Ink",
        "From hour",
        "09:30",
        "Band",
        "low",
        "%",
        "Apply",
        "Reset",
        "Close",
        EVERY_ASSET,
    ] {
        assert!(
            all.iter().any(|(text, _)| text == wanted),
            "{wanted}: {all:?}"
        );
    }
    assert!(!all.iter().any(|(text, _)| text.contains("unrenderable")));
    let (value, unit) = (place(&h, "4321"), place(&h, "ptsu"));
    assert!(
        unit.x > value.x && (unit.y - value.y).abs() < 6.0,
        "{value} {unit}"
    );
    assert!(!form(&h).dirty(), "{}", form(&h).call().input);
    let at = place(&h, "Points held");
    step_with(&mut h, [vec![egui::Event::PointerMoved(at)]]);
    h.run_steps(90);
    let all = painted_text(h.output());
    assert!(all.iter().any(|t| t == "Sum of the points."), "{all:?}");
}

#[test]
fn typing_apply_reset_close_and_escape_work_by_hand() {
    let mut h = opened(KINDS, TEST_WINDOW);
    let at = place(&h, "4321");
    type_in(&mut h, at, "77");
    assert_eq!(kept(&h, 0), InputValue::Int(4321), "not before Apply");
    assert!(form(&h).dirty());
    let at = place(&h, "09:30");
    type_in(&mut h, at, "8:05");
    let at = place(&h, "wordzero");
    type_in(&mut h, at, "Q");
    let boxes: Vec<_> = (h.get_all_by_role(egui::accesskit::Role::CheckBox))
        .map(|node| node.rect().center())
        .filter(|at| window(&h).contains(*at))
        .collect();
    assert_eq!(boxes.len(), 1);
    click_at(&mut h, boxes[0]);
    h.run_steps(2);
    press(&mut h, "Apply");
    assert_eq!(form(&h).error, None);
    assert!(!form(&h).dirty());
    assert_eq!(kept(&h, 0), InputValue::Int(77));
    assert_eq!(kept(&h, 2), InputValue::Bool(false));
    let InputValue::Str(word) = kept(&h, 3) else {
        panic!()
    };
    assert!(word.contains('Q'), "{word}");
    assert_eq!(kept(&h, 5), InputValue::Str("08:05".to_owned()));
    press(&mut h, "Reset");
    assert_eq!(kept(&h, 0), InputValue::Int(77), "not before Apply");
    place(&h, "4321");
    press(&mut h, "Apply");
    assert_eq!(kept(&h, 0), InputValue::Int(4321));
    assert_eq!(kept(&h, 3), InputValue::Str("wordzero".to_owned()));
    // An edit then Close is thrown away.
    let at = place(&h, "4321");
    type_in(&mut h, at, "55");
    press(&mut h, "Close");
    assert!(h.state().runtime.lock_inputs.is_none());
    assert_eq!(kept(&h, 0), InputValue::Int(4321));
    call(h.state_mut(), "t.js");
    h.run_steps(4);
    place(&h, "4321");
    step_with(&mut h, [key(egui::Key::Escape)]);
    h.run_steps(2);
    assert!(h.state().runtime.lock_inputs.is_none(), "Escape closes");
}

#[test]
fn a_refused_text_is_said_in_the_form_and_the_edit_stays() {
    let mut h = opened(KINDS, TEST_WINDOW);
    let at = place(&h, "wordzero");
    type_in(&mut h, at, &"long ".repeat(80));
    press(&mut h, "Apply");
    let error = form(&h).error.clone().expect("refused");
    assert!(form(&h).dirty());
    assert_eq!(kept(&h, 3), InputValue::Str("wordzero".to_owned()));
    let all = texts(&h);
    assert!(
        all.iter().any(|(text, _)| *text == error),
        "{error}: {all:?}"
    );
    let rect = window(&h);
    assert!(rect.right() <= 1400.0 && rect.left() >= 0.0, "{rect}");
    press(&mut h, "Reset");
    assert_eq!(form(&h).error, None);
}

#[test]
fn an_asset_is_chosen_and_has_its_own_value() {
    let mut h = opened(KINDS, TEST_WINDOW);
    press(&mut h, EVERY_ASSET);
    let other = painted_text_center(h.output(), "OTHER").expect("offered");
    click_at(&mut h, other);
    h.run_steps(3);
    assert_eq!(form(&h).asset(), Some("OTHER"));
    // One value for every asset: it takes no edit here.
    let at = place(&h, "wordzero");
    type_in(&mut h, at, "Q");
    assert!(!form(&h).dirty());
    let at = place(&h, "4321");
    type_in(&mut h, at, "88");
    // Another asset is not chosen while an edit waits for Apply.
    press(&mut h, "OTHER");
    assert_eq!(painted_text_center(h.output(), EVERY_ASSET), None);
    press(&mut h, "Apply");
    assert_eq!(kept(&h, 0), InputValue::Int(4321));
    let inputs = &h.state().runtime.watched_locks.watch.locks()[0].inputs;
    assert_eq!(inputs.assets["OTHER"]["n"], InputValue::Int(88));
    press(&mut h, "OTHER");
    let every = painted_text_center(h.output(), EVERY_ASSET).expect("offered");
    // Escape takes the open list away first, not the form.
    step_with(&mut h, [key(egui::Key::Escape)]);
    h.run_steps(2);
    assert!(h.state().runtime.lock_inputs.is_some(), "the list first");
    press(&mut h, "OTHER");
    click_at(&mut h, every);
    h.run_steps(3);
    place(&h, "4321");
}

/// Which untouched inputs the painted form already holds as edited.
#[test]
fn an_untouched_form_has_no_edit_whatever_the_input() {
    let mut wrong = Vec::new();
    for input in [
        r#"input.float("V", 0.3, { min: 0, max: 1 })"#,
        r#"input.float("V", 0.3, { min: 0, max: 1, step: 0.1 })"#,
        r#"input.float("V", 0.5, { min: 0, max: 1, step: 0.1 })"#,
        r#"input.float("V", 0.15, { min: 0, max: 1, step: 0.05 })"#,
        r#"input.float("V", 0.75, { min: 0, max: 10, step: 0.5 })"#,
        r#"input.float("V", 2.25, { min: 0, max: 10, step: 0.25 })"#,
        r#"input.float("V", 0.3, { min: 0, step: 0.1 })"#,
        r#"input.float("V", 0.123456789012, {})"#,
        r#"input.float("V", 40, { min: 0, max: 100000 })"#,
        r#"input.int("V", 5, { min: 1, max: 200 })"#,
        r#"input.int("V", 9007199254740991, {})"#,
        r##"input.color("V", "#11223300", {})"##,
        r#"input.time("V", "23:59", {})"#,
        r#"input.string("V", "", {})"#,
        r#"input.bool("V", false, {})"#,
    ] {
        let h = opened(input, TEST_WINDOW);
        if form(&h).dirty() {
            let (shown, kept) = form(&h).values(0).expect("one");
            wrong.push(format!("{input}: shows {shown:?}, kept {kept:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_asset_can_be_chosen_beside_a_stepped_slider() {
    let input = r#"input.float("V", 0.3, { min: 0, max: 1, step: 0.1, perAsset: true })"#;
    let mut h = opened(input, TEST_WINDOW);
    press(&mut h, EVERY_ASSET);
    let offered = painted_text_center(h.output(), "OTHER");
    press(&mut h, "Reset");
    press(&mut h, EVERY_ASSET);
    let after = painted_text_center(h.output(), "OTHER");
    assert!(offered.is_some(), "after Reset: {after:?}");
}

#[test]
fn many_inputs_leave_apply_on_the_screen() {
    let mut off = Vec::new();
    for (count, size) in [
        (10, TEST_WINDOW),
        (20, TEST_WINDOW),
        (30, TEST_WINDOW),
        (40, TEST_WINDOW),
        (12, MIN_WINDOW),
        (18, MIN_WINDOW),
    ] {
        let inputs: Vec<_> = (0..count)
            .map(|at| format!(r#"input.int("Input {at}", {at}, {{ unit: "pts" }});"#))
            .collect();
        let h = opened(&inputs.join("\n"), size);
        let apply = painted_texts_at(h.output());
        let apply = apply.iter().rev().find(|(text, _)| text == "Apply");
        let on = apply.is_some_and(|(_, at)| at.y + 8.0 < size.y);
        if !on {
            off.push(format!("{count} at {size}: {apply:?} in {}", window(&h)));
        }
    }
    assert!(off.is_empty(), "{off:#?}");
}

#[test]
fn long_words_keep_the_values_and_buttons_on_the_screen() {
    let label = "How many points the stop may be away from the entry price ".repeat(2);
    let hint = "h".repeat(200);
    let inputs =
        format!(r#"input.int("{label}", 4321, {{ unit: "twelve chars", hint: "{hint}" }});"#);
    for size in [TEST_WINDOW, MIN_WINDOW] {
        let h = opened(&inputs, size);
        for wanted in ["4321", "twelve chars", "Apply", "Close"] {
            let at = place(&h, wanted);
            assert!(
                at.x < size.x && at.x > 0.0 && at.y < size.y,
                "{wanted} {at} {size}"
            );
        }
        let rect = window(&h);
        assert!(rect.width() <= size.x, "{rect} in {size}");
    }
}

#[test]
fn the_tab_names_locks_only_with_inputs_and_reads_in_both_themes() {
    use quantick_appearance::{Builtin, contrast::contrast_ratio};
    let mut painted = Vec::new();
    for theme in [Builtin::Dark, Builtin::Light] {
        let (mut app, _commands) = app_with_history(4);
        (app.runtime.appearance.apply_builtin(theme, false)).expect("bundled");
        app.surfaces.dock.open_tab(DockTab::Strategies);
        let mut h = app_harness(app, TEST_WINDOW);
        h.run_steps(4);
        let none = words(&h);
        assert!(!none.iter().any(|text| text == HEADING));
        watch(h.state_mut(), "none.js", "lock(\"None\", {}, () => null);");
        h.run_steps(4);
        assert_eq!(words(&h), none, "a lock without inputs");
        watch(h.state_mut(), "t.js", &lock(KINDS));
        h.run_steps(4);
        let with = words(&h);
        for wanted in [HEADING, "Tested", "watched only"] {
            assert!(with.iter().any(|text| text == wanted), "{wanted}: {with:?}");
        }
        let was: std::collections::BTreeSet<_> = none.iter().collect();
        let new: Vec<_> = with
            .iter()
            .filter(|text| !was.contains(text))
            .cloned()
            .collect();
        let count = json!({ "script": "t.js", "counts": true });
        (h.state_mut()
            .control_action("trade.lock.script.count", 1, ActionOrigin::Human, count))
        .expect("counts");
        h.run_steps(3);
        assert!(
            painted_text(h.output())
                .iter()
                .any(|text| text == "counts on SIM")
        );
        // The gear of the row, right of its title.
        let row = painted_text_center(h.output(), "Tested").expect("the row");
        let all = painted_texts_at(h.output());
        let gear = all.iter().find(|(text, at)| {
            text == egui_phosphor::regular::GEAR && (at.y - row.y).abs() < 6.0 && at.x > row.x
        });
        click_at(&mut h, gear.expect("its gear").1);
        h.run_steps(5);
        assert!(
            texts(&h)
                .iter()
                .any(|(text, _)| text.contains("tighter value counts at once"))
        );
        let ground = h.ctx.global_style().visuals.window_fill;
        let rect = window(&h);
        let mut dim = Vec::new();
        for shape in &h.output().shapes {
            let egui::Shape::Text(text) = &shape.shape else {
                continue;
            };
            let at = text.visual_bounding_rect().center();
            // Apply is switched off, so dim on purpose.
            if !rect.contains(at) || ["", "Apply"].contains(&text.galley.text().trim()) {
                continue;
            }
            let own = text.galley.job.sections[0].format.color;
            let ink = text
                .override_text_color
                .unwrap_or(if own == egui::Color32::PLACEHOLDER {
                    text.fallback_color
                } else {
                    own
                });
            let [ink, ground] = [ink, ground].map(crate::scene_painter::premultiplied);
            let ratio = contrast_ratio(ink, ground);
            if ratio < 3.0 {
                dim.push((text.galley.text().to_owned(), ratio));
            }
        }
        assert!(dim.is_empty(), "{theme:?}: {dim:?}");
        let words: Vec<_> = texts(&h).into_iter().map(|(text, _)| text).collect();
        painted.push((new, words));
    }
    assert_eq!(painted[0], painted[1], "both themes paint the same words");
}

#[test]
fn a_lock_stopped_or_edited_under_its_open_form() {
    let mut h = opened(KINDS, TEST_WINDOW);
    let at = place(&h, "4321");
    type_in(&mut h, at, "77");
    let text =
        lock(r#"input.int("Points now", 10, { key: "n", max: 50 }); input.bool("New", true);"#);
    watch(h.state_mut(), "t.js", &text);
    h.run_steps(3);
    place(&h, "Points now");
    assert!(!form(&h).dirty(), "77 is over the new limit");
    let stop = json!({ "script": "t.js" });
    (h.state_mut()
        .control_action("trade.lock.script.stop", 1, ActionOrigin::Human, stop))
    .expect("stops");
    h.run_steps(3);
    assert!(h.state().runtime.lock_inputs.is_none());
    assert!(
        !painted_text(h.output())
            .iter()
            .any(|text| text == "Points now")
    );
}

#[test]
fn the_control_hooks_are_still_declared() {
    let declared = crate::hooks::declared_names();
    for name in ["ANNOTATE", "EVIDENCE", "MARK", "NOTIFY", "PANEL", "SCOPES"] {
        let name = format!("QUANTICK_CONTROL_{name}");
        assert!(declared.contains(name.as_str()), "{name}");
    }
}

#[test]
fn apply_sends_no_value_the_trader_left_alone() {
    let mut h = opened(
        r#"input.float("Risk", 0.75, { key: "risk", min: 0, max: 10, step: 0.5, looser: "up" });
input.int("Held", 4321, { key: "held" });"#,
        TEST_WINDOW,
    );
    let at = place(&h, "4321");
    type_in(&mut h, at, "77");
    press(&mut h, "Apply");
    assert_eq!(kept(&h, 1), InputValue::Int(77));
    assert_eq!(kept(&h, 0), InputValue::Float(0.75), "nobody touched it");
}
