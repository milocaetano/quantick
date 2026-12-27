//! Save, close and discard in the panel, by key and by click: what reaches the
//! file, where the keyboard goes, and that no key reaches the app meanwhile.
use super::*;
use quantick_control_wire::script_editor::{EditorOperation, by_hand};
use quantick_shell_runtime::hand_calls::Hand as _;
use quantick_ui_model::script_editor::Intent;

const BROKEN: &str = "indicator(\"Line\"); plot(missing);";
/// One-print bars have one price: only a sum moves the line.
const DOUBLE: &str = "indicator(\"Line\"); plot(close[0] * 2, \"line\");";
const SHIFT: egui::Modifiers = egui::Modifiers::SHIFT;

/// The panel open on `my-ema.js`, checked, in a window that has painted.
struct Panel {
    app: QuantickApp,
    ctx: egui::Context,
    directory: crate::scratch::ScratchDir,
    _commands: mpsc::Receiver<FeedCommand>,
}
impl Panel {
    fn new() -> Self {
        let (mut app, directory, commands) = copy_fixture();
        validate_open_editor(&mut app, 0);
        let ctx = egui::Context::default();
        run_frame(&mut app, &ctx);
        Self {
            app,
            ctx,
            directory,
            _commands: commands,
        }
    }
    /// [`Self::new`], the keyboard in the source and `source` typed over it.
    fn typed(source: &str) -> Self {
        let mut panel = Self::new();
        focus_source(&mut panel.app, &panel.ctx, BASE);
        let all = key_press_with(egui::Key::A, held_ctrl());
        panel.frame(vec![all, egui::Event::Paste(source.to_owned())]);
        panel.frame(vec![]);
        assert_eq!(panel.text(), source);
        panel
    }
    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        run_frame_with_events(&mut self.app, &self.ctx, events)
    }
    /// Press and release `key`, and let the frame after it paint.
    fn key(&mut self, key: egui::Key, held: egui::Modifiers) {
        self.frame(vec![key_press_with(key, held)]);
        self.frame(vec![key_release_with(key, held)]);
    }
    /// Click the panel's control that paints `text`.
    fn click(&mut self, text: &str) {
        self.frame(vec![]);
        let id = control(&mut self.app, &self.ctx, text);
        let stops = panel_stops(&self.ctx);
        let (_, rect) = stops.iter().find(|(stop, _)| *stop == id).unwrap();
        click_sized(&mut self.app, &self.ctx, TEST_WINDOW, rect.center());
        self.frame(vec![]);
    }
    fn asking(&self) -> bool {
        self.app.surfaces.script_editor.model_state.asking()
    }
    fn text(&self) -> String {
        editor(&self.app).text()
    }
    fn is_open(&self) -> bool {
        editor(&self.app).document.is_some()
    }
    fn on_file(&self) -> String {
        std::fs::read_to_string(self.directory.join("my-ema.js")).unwrap()
    }
    fn focused(&self) -> Option<egui::Id> {
        self.ctx.memory(|memory| memory.focused())
    }
    fn source(&self) -> egui::Id {
        let window = self.ctx.viewport_id();
        egui::Id::unique((window, "script-source", "my-ema.js"))
    }
    /// The control painting `text` has the keyboard.
    fn assert_on(&mut self, text: &str) {
        let id = control(&mut self.app, &self.ctx, text);
        assert_eq!(self.focused(), Some(id), "{text}");
    }
    /// The keyboard is in the source, so an order key is typed, not sent.
    fn assert_back_in_the_source(&mut self, after: &str) {
        assert_eq!(self.focused(), Some(self.source()), "after {after}");
        // The pointer over the chart: only the focus keeps the key in.
        let chart = egui::pos2(400.0, 400.0);
        self.frame(vec![egui::Event::PointerMoved(chart)]);
        let before = fired(&self.app);
        self.key(egui::Key::B, SHIFT);
        assert_eq!(fired(&self.app), before, "Shift+B after {after}");
    }
}

/// Ctrl+S and the button write the text, with an error in it too; a chart
/// goes on with the version it had and says it is stale.
#[test]
fn save_writes_the_text_and_gives_the_keyboard_back() {
    for by_key in [true, false] {
        for source in [DOUBLE, BROKEN] {
            let mut panel = Panel::typed(source);
            let before = values(&panel.app);
            if by_key {
                panel.key(egui::Key::S, held_ctrl());
            } else {
                panel.click("Save");
            }
            assert_eq!(panel.on_file(), source, "by key {by_key}");
            assert!(!editor(&panel.app).dirty);
            settle_indicators(&mut panel.app);
            let broken = source == BROKEN;
            assert_eq!(values(&panel.app) == before, broken, "{source}");
            let view = &panel.app.active_tab().flow_pane.indicators.all()[0];
            assert_eq!(view.stale.is_some(), broken, "{source}");
            assert_eq!(view.error, None, "{source}");
            panel.assert_back_in_the_source("Save");
        }
    }
}

/// Run, Discard, a refused save and the widen button give the keyboard back too.
#[test]
fn every_button_gives_the_keyboard_back_to_the_source() {
    let run = run_button();
    let widen = egui_phosphor::regular::CORNERS_OUT;
    for button in [&run, "Discard edits", widen, "Save"] {
        let mut panel = Panel::typed(HIGH_LINE);
        let refused = button == "Save";
        if refused {
            // The file is gone: nothing can be written over it.
            std::fs::remove_file(panel.directory.join("my-ema.js")).unwrap();
        }
        panel.click(button);
        if refused {
            assert_eq!(panel.text(), HIGH_LINE);
            assert!(editor(&panel.app).dirty);
            let output = panel.frame(vec![]);
            let painted = painted_text(&output);
            let said = painted.iter().any(|text| text.starts_with("Not saved: "));
            assert!(said, "{painted:?}");
        }
        panel.assert_back_in_the_source(button);
    }
}

/// A press on Save keeps the order keys out until the source has the keyboard:
/// one slow frame with the click, the move to the chart and the key in it, and
/// a press dragged off the button and let go over the chart.
#[test]
fn no_order_key_passes_a_press_that_ends_over_the_chart() {
    let chart = egui::pos2(400.0, 400.0);
    let moved = || egui::Event::PointerMoved(chart);
    let buy = || key_press_with(egui::Key::B, SHIFT);
    for focused in [true, false] {
        for one_frame in [true, false] {
            let name = format!("focused {focused}, one frame {one_frame}");
            let mut panel = Panel::typed(HIGH_LINE);
            let save = control(&mut panel.app, &panel.ctx, "Save");
            let stops = panel_stops(&panel.ctx);
            let save = stops.iter().find(|(id, _)| *id == save).unwrap().1.center();
            if !focused {
                panel.key(egui::Key::Escape, egui::Modifiers::NONE);
                assert_eq!(panel.focused(), None, "{name}");
            }
            let before = fired(&panel.app);
            if one_frame {
                let mut events = press_at(save, true);
                events.extend(press_at(save, false));
                events.extend([moved(), buy()]);
                panel.frame(events);
            } else {
                panel.frame(press_at(save, true));
                panel.frame(vec![moved(), buy()]);
                panel.frame(vec![key_release_with(egui::Key::B, SHIFT)]);
                let mut events = press_at(chart, false);
                events.push(buy());
                panel.frame(events);
            }
            panel.frame(vec![key_release_with(egui::Key::B, SHIFT)]);
            // egui presses what is under the pointer when the frame ends.
            assert_eq!(panel.on_file(), BASE, "{name}: nothing pressed");
            assert_eq!(fired(&panel.app), before, "{name}");
            panel.assert_back_in_the_source(&name);
        }
    }
}

/// A drag of the panel's edge let go over the chart presses no button: the
/// next order key is the chart's.
#[test]
fn a_dragged_edge_leaves_the_order_keys_to_the_chart() {
    let mut panel = Panel::typed(HIGH_LINE);
    let id = egui::Id::unique((panel.ctx.viewport_id(), "script_panel"));
    let rect = crate::dock::panel_rect(&panel.ctx, id).expect("the panel");
    panel.frame(press_at(rect.left_center(), true));
    // Past the widest it goes.
    let chart = egui::pos2(150.0, rect.center().y);
    panel.frame(vec![egui::Event::PointerMoved(chart)]);
    panel.frame(press_at(chart, false));
    let wider = crate::dock::panel_rect(&panel.ctx, id).expect("the panel");
    assert!(
        wider.width() > rect.width() && !wider.contains(chart),
        "{wider:?}"
    );
    let mut expected = fired(&panel.app);
    panel.key(egui::Key::B, SHIFT);
    expected.push("trade.order.placed buy".to_owned());
    assert_eq!(fired(&panel.app), expected);
    assert_eq!(panel.text(), HIGH_LINE);
}

/// A control with the keyboard that leaves or dims hands it to the source of
/// the script now open, so no order key passes and the next letter is typed.
#[test]
fn the_keyboard_never_leaves_with_the_control_that_had_it() {
    for what in [
        "Make a copy",
        "Save",
        "Discard edits",
        "the source",
        "a problem",
    ] {
        let mut panel = Panel::new();
        let text = |panel: &mut Panel, source: &str| {
            let source = source.to_owned();
            edit(&mut panel.app, Action::Type { source });
            panel.frame(vec![]);
        };
        if what == "a problem" {
            text(&mut panel, BROKEN);
            validate_open_editor(&mut panel.app, 1000);
            panel.frame(vec![]);
        } else if ["Save", "Discard edits"].contains(&what) {
            text(&mut panel, HIGH_LINE);
        }
        let held = match what {
            "the source" => panel.source(),
            "a problem" => {
                let stops = panel_stops(&panel.ctx);
                let row = stops.iter().max_by(|a, b| a.1.top().total_cmp(&b.1.top()));
                row.unwrap().0
            }
            button => control(&mut panel.app, &panel.ctx, button),
        };
        panel.ctx.memory_mut(|memory| memory.request_focus(held));
        // The pointer over the chart: only the focus keeps the keys in.
        let chart = egui::pos2(400.0, 400.0);
        panel.frame(vec![egui::Event::PointerMoved(chart)]);
        let id = "my-ema.js".to_owned();
        match what {
            "Make a copy" => panel.key(egui::Key::Enter, egui::Modifiers::NONE),
            "the source" => {
                let new_id = "other.js".to_owned();
                edit(&mut panel.app, Action::Copy { id, new_id });
            }
            "Save" => edit(&mut panel.app, Action::Save),
            _ => edit(&mut panel.app, Action::Discard),
        }
        if what == "a problem" {
            validate_open_editor(&mut panel.app, 2000);
        }
        let (before, text) = (fired(&panel.app), panel.text());
        for frame in 0..5 {
            let letter = egui::Event::Text("S".into());
            panel.frame(vec![key_press_with(egui::Key::S, SHIFT), letter]);
            panel.frame(vec![key_release_with(egui::Key::S, SHIFT)]);
            assert_eq!(fired(&panel.app), before, "{what}, {frame}");
        }
        let open = editor(&panel.app).document.as_ref().unwrap().id.clone();
        let source = egui::Id::unique((panel.ctx.viewport_id(), "script-source", &open));
        assert_eq!(panel.focused(), Some(source), "{what}");
        assert!(panel.text().len() >= text.len() + 4, "{what} types");
    }
}

/// Run adds the script to a chart it is not on once its check ends clean, and
/// saves one that does not load without adding it.
#[test]
fn run_adds_a_clean_script_and_never_a_broken_one() {
    for source in [HIGH_LINE, BROKEN] {
        let mut panel = Panel::typed(source);
        let tab = panel.app.runtime.tabs.active_id();
        let mut adapter = panel.app.layout_adapter();
        (adapter.indicator_layout()).remove_layout_indicators((tab, PaneSide::Flow));
        settle_indicators(&mut panel.app);
        let shown = |panel: &Panel| panel.app.active_tab().flow_pane.indicators.all().len();
        assert_eq!(shown(&panel), 0);
        panel.key(egui::Key::Enter, held_ctrl());
        assert_eq!(panel.on_file(), source);
        validate_open_editor(&mut panel.app, 60_000);
        panel.frame(vec![]);
        settle_indicators(&mut panel.app);
        assert_eq!(shown(&panel), usize::from(source == HIGH_LINE), "{source}");
    }
}

/// The edits come back whole, the last letter typed just before the discard
/// among them, whoever discarded or replaced them.
#[test]
fn ctrl_z_brings_discarded_edits_back() {
    let discard = || by_hand(EditorOperation::Discard);
    let source = CLOSE_LINE.to_owned();
    let replace = || {
        by_hand(EditorOperation::ReplaceSource {
            source: source.clone(),
        })
    };
    for (who, call) in [
        ("the button", None),
        ("an agent", Some(discard())),
        ("an agent's new source", Some(replace())),
    ] {
        let mut panel = Panel::typed(HIGH_LINE);
        panel.key(egui::Key::End, egui::Modifiers::COMMAND);
        panel.frame(vec![egui::Event::Text("q".into())]);
        let edits = panel.text();
        assert!(edits.ends_with('q'));
        match call {
            None => panel.click("Discard edits"),
            Some(call) => {
                panel.app.as_window().invoke(call).unwrap();
                panel.frame(vec![]);
            }
        }
        assert_ne!(panel.text(), edits, "{who}");
        panel.key(egui::Key::Z, held_ctrl());
        assert_eq!(panel.text(), edits, "{who}");
    }
}

/// × asks over unsaved edits, the keyboard on Save and close, and each answer
/// does what it says by key and by click. A source with an error closes too.
#[test]
fn the_close_question_answers_by_key_and_by_click() {
    let (cancel, without, save) = ("Cancel", "Close without saving", "Save and close");
    let (escape, enter) = (egui::Key::Escape, egui::Key::Enter);
    for (source, answer, keys) in [
        (HIGH_LINE, cancel, Some(vec![escape])),
        (HIGH_LINE, without, Some(vec![egui::Key::Tab, enter])),
        (HIGH_LINE, save, Some(vec![enter])),
        (HIGH_LINE, cancel, None),
        (HIGH_LINE, without, None),
        (BROKEN, save, None),
    ] {
        let mut panel = Panel::typed(source);
        let written = panel.on_file();
        panel.click("×");
        assert!(panel.asking() && panel.is_open());
        panel.assert_on(save);
        match keys.clone() {
            None => panel.click(answer),
            Some(keys) => {
                for key in keys {
                    let back = key == egui::Key::Tab;
                    panel.key(key, if back { SHIFT } else { egui::Modifiers::NONE });
                }
            }
        }
        let name = format!("{answer} by {keys:?}: {source}");
        assert!(!panel.asking(), "{name}");
        assert_eq!(panel.is_open(), answer == cancel, "{name}");
        let expected = if answer == save { source } else { &written };
        assert_eq!(panel.on_file(), expected, "{name}");
        if answer == cancel {
            assert_eq!(panel.text(), source, "{name}");
            panel.assert_back_in_the_source(&name);
        } else {
            // The chart has the keyboard again.
            assert_eq!(panel.focused(), None, "{name}");
            let mut fires = fired(&panel.app);
            panel.key(egui::Key::B, SHIFT);
            fires.push("trade.order.placed buy".to_owned());
            assert_eq!(fired(&panel.app), fires, "{name}");
        }
    }
}

/// The accent follows the keyboard, so Enter's answer is the one that shows.
#[test]
fn the_accent_is_on_the_answer_with_the_keyboard() {
    let mut panel = Panel::typed(HIGH_LINE);
    panel.click("×");
    let answers = ["Save and close", "Close without saving", "Cancel"];
    for answer in answers {
        panel.assert_on(answer);
        let accent = crate::theme::get(&panel.ctx).accent();
        let output = panel.frame(vec![]);
        let texts = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(&text.galley.job),
            _ => None,
        });
        let accented = texts.filter(|job| job.sections[0].format.color == accent);
        let shown: Vec<_> = accented.map(|job| job.text.as_str()).collect();
        let shown = shown.into_iter().filter(|text| answers.contains(text));
        assert_eq!(shown.collect::<Vec<_>>(), [answer]);
        panel.key(egui::Key::Tab, SHIFT);
    }
}

/// Manage workspaces' own delete question takes the panel's place, and its
/// Enter: the edits stay unsaved and open.
#[test]
fn the_close_question_gives_way_to_a_delete_in_manage_workspaces() {
    let mut panel = Panel::typed(HIGH_LINE);
    panel.click("×");
    let tab = panel.app.runtime.tabs.active_id();
    let menu = &mut panel.app.chrome.window_menu.tab_workspace;
    menu.open_manage(tab);
    menu.manage.as_mut().unwrap().armed = Some("Other".to_owned());
    panel.frame(vec![]);
    panel.frame(vec![]);
    assert!(!panel.asking() && panel.focused().is_none());
    panel.key(egui::Key::Enter, egui::Modifiers::NONE);
    assert!(panel.is_open());
    let kept = (panel.text(), panel.on_file());
    assert_eq!(kept, (HIGH_LINE.to_owned(), BASE.to_owned()));
}

/// While the question is up no key reaches the app, wherever the focus and the
/// pointer are, and none of them answers it; the kill switch always fires.
#[test]
fn no_key_passes_the_close_question_but_the_kill_switch() {
    let mut panel = Panel::typed(BROKEN);
    let written = panel.on_file();
    panel.click("×");
    let stops: Vec<_> = panel_stops(&panel.ctx)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert!(
        stops.len() > 6,
        "the answers, the buttons, the source: {stops:?}"
    );
    let outside = panel.ctx.viewport(|last| {
        let mut all = last.prev_pass.widgets.layers().flat_map(|(_, all)| all);
        all.find(|w| w.enabled && w.sense.is_focusable() && !stops.contains(&w.id))
            .map(|widget| widget.id)
    });
    let nowhere = [None, Some(outside.expect("a control outside the panel"))];
    let places = nowhere.into_iter().chain(stops.into_iter().map(Some));
    let ctrl = held_ctrl();
    let quiet = [
        (egui::Key::B, SHIFT),
        (egui::Key::S, SHIFT),
        (egui::Key::R, SHIFT),
        (egui::Key::F, SHIFT),
        (egui::Key::X, SHIFT),
        (egui::Key::R, ctrl),
        (egui::Key::L, ctrl),
        (egui::Key::W, ctrl),
        (egui::Key::S, ctrl),
        (egui::Key::Num1, ctrl),
        (egui::Key::Enter, ctrl),
    ];
    let mut expected = fired(&panel.app);
    for place in places {
        for (key, held) in quiet {
            let name = format!("{key:?} {held:?} with the focus on {place:?}");
            panel
                .ctx
                .memory_mut(|memory| match (place, memory.focused()) {
                    (Some(id), _) => memory.request_focus(id),
                    (None, Some(id)) => memory.surrender_focus(id),
                    (None, None) => {}
                });
            let (chart, text) = (egui::pos2(400.0, 400.0), panel.text());
            let chart = egui::Event::PointerMoved(chart);
            panel.frame(vec![chart, key_press_with(key, held)]);
            panel.frame(vec![key_release_with(key, held)]);
            assert_eq!(fired(&panel.app), expected, "{name}");
            // In the source Ctrl+W deletes a word: back to editing, so the
            // question leaves.
            let edits = place == Some(panel.source()) && key == egui::Key::W;
            assert_eq!(panel.asking(), !edits, "{name}");
            assert_eq!(panel.text() == text, !edits, "{name}");
            if edits {
                panel.click("×");
            }
            assert_eq!(panel.on_file(), written, "{name}");
            assert!(!panel.app.chrome.title_bar.surface.is_home(), "{name}");
            let window = &panel.app.chrome.window_menu.tab_workspace;
            assert!(!window.asking(), "{name}");
        }
        panel.key(egui::Key::K, ctrl | SHIFT);
        expected.push("trade.kill.tripped ".to_owned());
        assert_eq!(fired(&panel.app), expected, "{place:?}");
    }
}

/// Another version lands on file in the very frame Enter is pressed: that
/// Enter answers nothing, and the keyboard is on Cancel from then on.
#[test]
fn enter_never_writes_over_a_version_that_just_landed() {
    let mut panel = Panel::typed(HIGH_LINE);
    panel.click("×");
    std::fs::write(panel.directory.join("my-ema.js"), CLOSE_LINE).unwrap();
    let landed = Intent::OnFile {
        modified: std::time::SystemTime::now(),
        source: CLOSE_LINE.to_owned(),
    };
    _ = panel.app.surfaces.script_editor.update(landed);
    panel.key(egui::Key::Enter, egui::Modifiers::NONE);
    assert!(panel.asking() && panel.is_open());
    panel.assert_on("Cancel");
    panel.key(egui::Key::Enter, egui::Modifiers::NONE);
    assert!(!panel.asking() && panel.is_open());
    assert_eq!(
        (panel.on_file().as_str(), panel.text().as_str()),
        (CLOSE_LINE, HIGH_LINE)
    );
    // Loading that version is one step of undo as well.
    panel.click("Load that version");
    assert_eq!(panel.text(), CLOSE_LINE);
    let output = panel.frame(vec![]);
    assert!(painted_text_center(&output, CLOSE_LINE).is_some());
    panel.key(egui::Key::Z, held_ctrl());
    assert_eq!(panel.text(), HIGH_LINE);
}

/// Enter held on × opens the question and does not answer it.
#[test]
fn a_held_enter_opens_the_question_and_never_answers_it() {
    let mut panel = Panel::typed(HIGH_LINE);
    let close = control(&mut panel.app, &panel.ctx, "×");
    panel.ctx.memory_mut(|memory| memory.request_focus(close));
    panel.frame(vec![]);
    for repeats in [1, 0, 1, 2, 0, 1] {
        panel.frame(vec![key_press(egui::Key::Enter); repeats]);
        assert!(panel.asking() && panel.is_open());
    }
    panel.frame(vec![key_release_with(
        egui::Key::Enter,
        egui::Modifiers::NONE,
    )]);
    panel.key(egui::Key::Enter, egui::Modifiers::NONE);
    assert!(!panel.is_open());
    assert_eq!(panel.on_file(), HIGH_LINE);
    // That Enter's release came with no panel: the next one is typed.
    let id = "my-ema.js".to_owned();
    edit(&mut panel.app, Action::Open { id });
    focus_source(&mut panel.app, &panel.ctx, HIGH_LINE);
    panel.key(egui::Key::Enter, egui::Modifiers::NONE);
    assert_eq!(panel.text().lines().count(), 2);
}

/// Quitting takes the panel's question down and asks its own. Cancelled, by
/// key or by mouse, the text is still there and has the keyboard.
#[test]
fn quitting_replaces_the_panel_s_question() {
    for by_mouse in [false, true] {
        let mut panel = Panel::typed(BROKEN);
        panel.click("×");
        close_requested_frame(&mut panel.app, &panel.ctx);
        let output = panel.frame(vec![]);
        assert!(!panel.asking());
        let queue = &panel.app.chrome.window_menu.tab_workspace.close;
        let prompt = quantick_control_handlers::workspace_book::close_prompt(queue).unwrap();
        assert!(
            prompt
                .body
                .starts_with("my-ema has edits that are not saved.")
        );
        if by_mouse {
            let cancel = painted_text_center(&output, "Cancel").unwrap();
            click_sized(&mut panel.app, &panel.ctx, TEST_WINDOW, cancel);
        } else {
            panel.key(egui::Key::Escape, egui::Modifiers::NONE);
        }
        assert!(!panel.app.chrome.window_menu.tab_workspace.asking());
        assert_eq!(panel.text(), BROKEN);
        assert_eq!(panel.on_file(), BASE);
        panel.assert_back_in_the_source("the window's Cancel");
    }
}

/// The hand's Ctrl+S and an agent's calls leave the same bytes, the line ends
/// of the file kept.
#[test]
fn the_hand_and_an_agent_write_the_same_file() {
    let mut files = Vec::new();
    for by_agent in [false, true] {
        let mut panel = Panel::new();
        let crlf = BASE.replace('\n', "\r\n");
        std::fs::write(panel.directory.join("my-ema.js"), &crlf).unwrap();
        let id = "my-ema.js".to_owned();
        edit(&mut panel.app, Action::Open { id });
        panel.frame(vec![]);
        if by_agent {
            let source = crlf.replace("close[0]", "high[0]");
            let calls = [
                EditorOperation::ReplaceSource { source },
                EditorOperation::Save,
            ];
            for operation in calls {
                (panel.app.as_window().invoke(by_hand(operation))).unwrap();
            }
        } else {
            let source = panel.source();
            panel.ctx.memory_mut(|memory| memory.request_focus(source));
            panel.frame(vec![]);
            let text = panel.text().replace("close[0]", "high[0]");
            let all = key_press_with(egui::Key::A, held_ctrl());
            panel.frame(vec![all, egui::Event::Paste(text)]);
            panel.key(egui::Key::S, held_ctrl());
        }
        files.push(std::fs::read(panel.directory.join("my-ema.js")).unwrap());
    }
    assert!(files[0].windows(7).any(|bytes| bytes == b"high[0]"));
    assert_eq!(files[0], files[1]);
}

/// A built-in has no Save, and typing at it lights the row that says why
/// with nothing else said.
#[test]
fn a_built_in_says_why_it_is_not_typed_in() {
    let mut panel = Panel::new();
    let id = "ema.js".to_owned();
    edit(&mut panel.app, Action::Open { id });
    let output = panel.frame(vec![]);
    let texts = painted_text(&output);
    let paints = |text: &str| texts.iter().any(|painted| painted == text);
    assert!(paints("Add to chart") && !paints("Save") && !paints(&run_button()));
    let source = egui::Id::unique((panel.ctx.viewport_id(), "script-source", "ema.js"));
    panel.ctx.memory_mut(|memory| memory.request_focus(source));
    panel.frame(vec![]);
    let text = panel.text();
    panel.frame(vec![egui::Event::Text("q".into())]);
    assert_eq!(panel.text(), text);
    assert_eq!(
        panel.app.surfaces.script_editor.view.lit.as_deref(),
        Some("ema.js")
    );
    panel.click("×");
    assert!(!panel.is_open(), "nothing to ask");
}

/// At its narrowest every button and answer stays inside the panel, and the
/// dot stays when the name is cut.
#[test]
fn a_narrow_panel_keeps_its_buttons_and_the_dot() {
    let mut panel = Panel::typed(HIGH_LINE);
    crate::theme::install_fonts(&panel.ctx);
    let long = format!("{}.js", "opening-range-breakout-".repeat(3));
    edit(&mut panel.app, Action::Discard);
    let (id, new_id) = ("base.js".to_owned(), long);
    edit(&mut panel.app, Action::Copy { id, new_id });
    let source = HIGH_LINE.to_owned();
    edit(&mut panel.app, Action::Type { source });
    let window = egui::vec2(700.0, 700.0);
    let frame = |panel: &mut Panel| run_sized_frame(&mut panel.app, &panel.ctx, window, vec![]);
    frame(&mut panel);
    frame(&mut panel);
    _ = panel.app.surfaces.script_editor.update(Intent::Close);
    frame(&mut panel);
    let output = frame(&mut panel);
    let id = egui::Id::unique((panel.ctx.viewport_id(), "script_panel"));
    let rect = crate::dock::panel_rect(&panel.ctx, id).expect("the panel");
    assert!(rect.width() <= 420.0, "{rect:?}");
    let run = run_button();
    let dot = egui_phosphor::regular::DOT;
    let shown = [
        dot,
        "Save",
        &run,
        "×",
        "Cancel",
        "Close without saving",
        "Save and close",
    ];
    let texts = crate::paint_test_support::painted_texts_at(&output);
    let font = egui::FontId::proportional(12.0);
    let drawn = panel.ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, dot));
    assert!(drawn, "the app's fonts draw the dot");
    for text in shown {
        let mut named = texts.iter().filter(|(painted, _)| painted == text);
        assert!(
            named.any(|(_, at)| rect.contains(*at)),
            "{text} in {rect:?}"
        );
    }
}
