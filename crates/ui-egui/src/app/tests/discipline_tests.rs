//! The Discipline window reaches the lock from the window: the menu row opens
//! it on the rules the next session starts with, and its Lock now and Save
//! are the hand's `trade.lock.lock_now` and `trade.lock.set`. What an edit
//! decides is `quantick_paper::trading_lock`'s, tested there; how an answer
//! settles the form is `quantick_ui_model::discipline`'s.

use quantick_control_wire::trade_lock::{CHANGED_EVENT_KIND, RESTORED_EVENT_KIND};
use quantick_paper::trading_lock::store::{HostedLock, beside, load_rules, save_rules};
use quantick_paper::trading_lock::{LockMode, LockRulesState, Preset};
use quantick_shell_runtime::hand_calls::Hand as _;
use quantick_workspace::canvas::{CanvasRect, PaneKind};

use super::*;
use crate::canvas_layout::preset;
use egui::Shape;

#[test]
fn the_menu_row_opens_the_window_and_its_lock_now_and_save_are_the_hands_named_calls() {
    let (mut app, _commands) = app_with_history(4);
    let ctx = egui::Context::default();
    crate::app::menu_bar::apply_menu_command_on(
        &mut app,
        &ctx,
        crate::app::menu_bar::MenuCommand::window(quantick_session::window_act::WindowAct::Open(
            "discipline",
        )),
    );
    run_frame(&mut app, &ctx);
    assert!(
        app.chrome.discipline.is_some(),
        "the row opens it with every rule off"
    );

    // A frame hands every tab's account the lock.
    app.runtime.drain_tabs(&app.config);
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let save = quantick_control_handlers::trade_lock::set_rules(standard);
    app.as_window().invoke(save).expect("the trader's grant");
    app.chrome.discipline.as_mut().expect("open").lock_now = true;
    run_frame(&mut app, &ctx);
    let report = app.runtime.lock.handle.report();
    assert!(report.routes.iter().any(|row| row.manual), "locked");
}

/// How the app answers a rule change.
#[derive(Clone, Copy, Debug, PartialEq)]
enum App {
    /// The tab plays a recording whose control trace cannot be written: the
    /// call is refused, though the lock itself would take the change.
    Refuses,
    /// Control access is not installed.
    NoAccess,
    /// Control access has no identity to sign a call with.
    NoIdentity,
    Takes,
}

const REFUSED: &str = ": the replay's control trace cannot be written";

/// The control trace of the recording in `dir`; a folder there refuses it.
fn trace(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join("20260316.csv.control-trace.jsonl")
}

/// The app answering as `answers`, over a rules file that does not read and
/// a copy of the Standard rules, in `dir`; the Discipline window is open.
fn broken_rules(dir: &std::path::Path, answers: App) -> (QuantickApp, egui::Context) {
    let (mut app, _commands) = app_with_history(4);
    let rules = dir.join("trading-lock.toml");
    let standard = Preset::Standard.rules(LockMode::Refuse);
    save_rules(&beside(&rules, "last-good"), &standard).expect("saved");
    std::fs::write(&rules, "[max_size]\nenabled = \"yes\"\n").unwrap();
    app.runtime.lock = HostedLock::open(rules, dir.join("day.toml"));
    match answers {
        App::Refuses => {
            let link = quantick_feed::replay::test_support::detached_link(recording_at(dir));
            crate::shell::play_detached(app.active_tab_mut(), link);
            std::fs::create_dir(trace(dir)).unwrap();
        }
        App::NoAccess => _ = app.gateway_slot().take(),
        App::NoIdentity => {
            let access = app.gateway_slot().as_mut().expect("installed");
            access.seat_mut_for_test().forget_identity();
        }
        App::Takes => {}
    }
    app.chrome.windows.insert("discipline");
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    (app, ctx)
}

fn press(app: &mut QuantickApp, ctx: &egui::Context, label: &str) {
    let output = run_frame(app, ctx);
    let at = painted_text_center(&output, label).expect(label);
    click_sized(app, ctx, TEST_WINDOW, at);
}

/// Whether a painted text says `words`.
fn says(app: &mut QuantickApp, ctx: &egui::Context, words: &str) -> bool {
    let output = run_frame(app, ctx);
    painted_text(&output)
        .iter()
        .any(|text| text.contains(words))
}

/// The lock's rows in the journal; none without control access.
fn lock_rows(app: &QuantickApp) -> Vec<String> {
    if app.control.control_access.is_none() {
        return Vec::new();
    }
    let mut kinds = journal_kinds(app);
    kinds.retain(|kind| kind.starts_with("trade.lock."));
    kinds
}

#[test]
fn save_keeps_the_rules_only_when_the_app_takes_them_or_has_no_control_access() {
    for answers in [App::Refuses, App::NoAccess, App::NoIdentity, App::Takes] {
        let dir = crate::scratch::ScratchDir::new("discipline-save");
        let (mut app, ctx) = broken_rules(dir.path(), answers);
        let form = app.chrome.discipline.as_mut().expect("open");
        *form.text_mut("max_size.contracts") = "7".to_owned();
        press(&mut app, &ctx, "Save");

        let report = app.runtime.lock.handle.report();
        let refused = answers == App::Refuses;
        let kept = report.wanted().max_size.contracts == 7.into();
        assert_eq!(kept, !refused, "{answers:?}: what is stored");
        assert_eq!(says(&mut app, &ctx, REFUSED), refused, "{answers:?}");
        let rows: &[&str] = match answers {
            App::Takes => &[CHANGED_EVENT_KIND],
            App::Refuses | App::NoAccess | App::NoIdentity => &[],
        };
        assert_eq!(lock_rows(&app), rows, "{answers:?}");
        if !refused {
            assert!(app.chrome.discipline.is_none(), "{answers:?}: closed");
            continue;
        }
        let copy = Preset::Standard.rules(LockMode::Refuse);
        assert_eq!(report.wanted(), &copy, "nothing kept");
        assert_ne!(report.rules_file, LockRulesState::Read, "nor replaced");
        let form = app.chrome.discipline.as_mut().expect("still open");
        assert_eq!(form.text_mut("max_size.contracts"), "7", "as typed");

        press(&mut app, &ctx, "7");
        assert!(says(&mut app, &ctx, REFUSED), "a click is no edit");
        run_frame_with_events(&mut app, &ctx, vec![egui::Event::Text("1".to_owned())]);
        assert!(!says(&mut app, &ctx, REFUSED), "gone on the next edit");
        std::fs::remove_dir(trace(dir.path())).unwrap();
        press(&mut app, &ctx, "Save");
        assert!(app.chrome.discipline.is_none(), "then it saves");
        assert_eq!(lock_rows(&app), [CHANGED_EVENT_KIND]);
    }
}

#[test]
fn restore_puts_the_rules_back_only_when_the_app_does_or_has_no_control_access() {
    for answers in [App::Refuses, App::NoAccess, App::NoIdentity, App::Takes] {
        let dir = crate::scratch::ScratchDir::new("discipline-restore");
        let (mut app, ctx) = broken_rules(dir.path(), answers);
        app.chrome.discipline = None;
        press(&mut app, &ctx, "Restore last rules");

        let refused = answers == App::Refuses;
        let restored = app.runtime.lock.handle.rules_file() == LockRulesState::Read;
        assert_eq!(restored, !refused, "{answers:?}: what is stored");
        assert_eq!(says(&mut app, &ctx, REFUSED), refused, "{answers:?}");
        let banner = says(&mut app, &ctx, "its rules file cannot be read");
        assert_eq!(banner, refused, "{answers:?}: the banner stands");
        let rows: &[&str] = match answers {
            App::Takes => &[RESTORED_EVENT_KIND],
            App::Refuses | App::NoAccess | App::NoIdentity => &[],
        };
        assert_eq!(lock_rows(&app), rows, "{answers:?}");
        if refused {
            std::fs::remove_dir(trace(dir.path())).unwrap();
            press(&mut app, &ctx, "Restore last rules");
            assert!(!says(&mut app, &ctx, REFUSED), "gone on the next success");
            assert!(app.runtime.lock.handle.report().wanted().max_size.enabled);
        }
    }
}

#[test]
fn the_window_opens_clear_of_restore_which_puts_the_restored_rules_in_its_form() {
    let dir = crate::scratch::ScratchDir::new("discipline-restore-form");
    let (mut app, ctx) = broken_rules(dir.path(), App::Takes);
    let form = app.chrome.discipline.as_mut().expect("open");
    *form.text_mut("max_size.contracts") = "7".to_owned();
    press(&mut app, &ctx, "Restore last rules");

    let restored = app.runtime.lock.handle.report().wanted().clone();
    assert_eq!(restored, Preset::Standard.rules(LockMode::Refuse));
    let form = app.chrome.discipline.as_mut().expect("still open");
    assert_eq!(form.text_mut("max_size.contracts"), "2", "as restored");
    press(&mut app, &ctx, "Save");
    assert_eq!(app.runtime.lock.handle.report().wanted(), &restored);
}

#[test]
fn rules_saved_but_refused_by_the_disk_are_said_once_the_window_closed_and_written_at_exit() {
    let dir = crate::scratch::ScratchDir::new("discipline-disk");
    let (mut app, ctx) = broken_rules(dir.path(), App::Takes);
    let rules = dir.path().join("trading-lock.toml");
    let standard = Preset::Standard.rules(LockMode::Refuse);
    save_rules(&rules, &standard).expect("saved");
    app.runtime.lock = HostedLock::open(rules.clone(), dir.path().join("day.toml"));
    run_frame(&mut app, &ctx);
    // The durable write stages its temporary file under this name.
    let staged = dir.path().join("trading-lock.toml.tmp");
    std::fs::create_dir_all(staged.join("inside")).unwrap();

    let form = app.chrome.discipline.as_mut().expect("open");
    *form.text_mut("max_size.contracts") = "7".to_owned();
    press(&mut app, &ctx, "Save");
    app.runtime.drain_tabs(&app.config);
    assert!(app.chrome.discipline.is_none(), "closed");
    assert!(says(&mut app, &ctx, "in use but not saved to disk"));
    assert_eq!(load_rules(&rules), standard, "the file is behind");

    std::fs::remove_dir_all(&staged).unwrap();
    eframe::App::on_exit(&mut app, None);
    assert_eq!(load_rules(&rules).max_size.contracts, 7.into());
    assert!(!says(&mut app, &ctx, "not saved to disk"), "gone");
}

fn float_flow(app: &mut QuantickApp, top: f32) {
    let canvas = &mut app.active_tab_mut().canvas;
    let panes = canvas.state.panes();
    let flow = panes.iter().find(|pane| pane.1 == PaneKind::Flow);
    let over = CanvasRect::new(300.0, top, 700.0, 400.0);
    canvas.state.float(flow.unwrap().0, over).unwrap();
}

/// Whether nothing opaque is painted over the strip's "too far" at `at`.
fn on_top(output: &egui::FullOutput, at: egui::Pos2) -> bool {
    let says = |shape: &Shape| matches!(shape, Shape::Text(t) if t.galley.text() == "too far");
    let hides = |shape: &Shape| matches!(shape, Shape::Rect(r) if r.fill.is_opaque() && r.rect.contains(at));
    let shapes = output.shapes.iter().map(|clipped| &clipped.shape);
    !shapes.skip_while(|shape| !says(shape)).any(hides)
}

/// Sent by hand on one, while the other has the focus; the floating one stands
/// over the docked one's top.
#[test]
fn a_lock_scripts_message_stands_on_the_chart_that_sent_the_order() {
    let (docked, floating) = (PaneSide::Time(0), PaneSide::Flow);
    for (sender, focus) in [(docked, floating), (floating, docked)] {
        let (mut h, _commands) = super::canvas_support::split_harness(200);
        float_flow(h.state_mut(), 60.0);
        let tab = h.state_mut().active_tab_mut();
        // A price, for an order to rest beside.
        tab.ingest_live_trade_at(&trade(4), 0);
        tab.focus = focus;
        h.run_steps(2);
        let area = |app: &QuantickApp| {
            let chart = app.active_tab().pane(sender).frame.chart_area;
            chart.expect("drawn").egui()
        };
        let at = area(h.state()).left_center() + egui::vec2(150.0, 40.0);
        click_with(&mut h, at, egui::Modifiers::SHIFT);
        let tab = h.state_mut().active_tab_mut();
        let resting = tab.paper.working_orders().len();
        assert_eq!(resting, 1, "{sender:?} at {at}");
        tab.focus = focus;
        tab.paper.say_on_strip("too far", Instant::now());
        let output = move_with(&mut h, at, egui::Modifiers::NONE);
        let said = painted_text_center(&output, "too far").unwrap();
        assert!(area(h.state()).contains(said) && on_top(&output, said));
        let tab = h.state().active_tab();
        assert_eq!((tab.strip_side(), tab.focused_side()), (sender, focus));
    }
}

/// Where the frame painted the strip's sentence: on its own chart, below what
/// hangs over the window's top.
#[test]
fn a_lock_scripts_message_is_painted_on_its_own_chart_below_the_banner() {
    let dir = crate::scratch::ScratchDir::new("discipline-strip");
    let (mut app, ctx) = broken_rules(dir.path(), App::Takes);
    app.chrome.discipline = None;
    assert!(!says(&mut app, &ctx, "LOCK SCRIPT"), "nothing said");
    let paper = &mut app.active_tab_mut().paper;
    paper.say_on_strip("too far", Instant::now());
    // With the drawn orders and position off, orders go on being sent.
    let mut out = quantick_layers::LayerActions::default();
    (app.focused_pane_mut()).set_layer_visible(ChartLayer::PaperTrading, false, &mut out);
    let (big, small) = (TEST_WINDOW, MIN_WINDOW);
    for (size, floats) in [(big, false), (small, false), (big, true)] {
        if floats {
            let tab = app.active_tab_mut();
            _ = quantick_session::tab::layout::pick(tab, preset("time+flow").unwrap());
            run_frame_at(&mut app, &ctx, size);
            app.active_tab_mut().focus = PaneSide::Flow;
            float_flow(&mut app, 300.0);
        }
        run_frame_at(&mut app, &ctx, size);
        let output = run_frame_sized(&mut app, &ctx, size, vec![], egui::Modifiers::NONE);
        let at = painted_text_center(&output, "too far").expect("painted");
        let id = egui::Id::unique("lock-unreadable");
        let banner = ctx.memory(|memory| memory.area_rect(id)).expect("up");
        let chart = app.active_tab().focused_pane().frame.chart_area;
        assert!(at.y > chart.expect("a chart").top, "{at}");
        assert!(at.y > banner.bottom() && at.x < size.x, "{at} {banner}");
        assert_eq!(app.active_tab().focused_pane().frame.docked, !floats);
        assert!(on_top(&output, at), "nothing is painted over it");
    }
    let _ends = adopt_second_tab(&mut app, "ETHUSDT");
    assert!(!says(&mut app, &ctx, "LOCK SCRIPT"), "another chart");
}

/// Pressed at once a button does nothing; later the one pressed answers through the
/// hand's call, and Enter never does.
#[test]
fn a_locks_question_is_answered_by_its_button_and_by_no_key() {
    let (mut app, _commands) = app_with_history(4);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    app.runtime.drain_tabs(&app.config);
    let asks = quantick_session::lock_notices::pause_question();
    let paper = &mut app.active_tab_mut().paper;
    assert!(paper.ask_on_strip(asks, Instant::now()));
    run_frame(&mut app, &ctx);
    press(&mut app, &ctx, "Pause");
    let none = egui::Modifiers::NONE;
    let enter = vec![key_press_with(egui::Key::Enter, none)];
    run_frame_with_modifiers(&mut app, &ctx, enter, none);
    assert!(says(&mut app, &ctx, "Pause for 15 minutes?"), "it stands");
    let off = vec![egui::Event::PointerMoved(egui::pos2(5.0, 5.0))];
    run_frame_sized(&mut app, &ctx, TEST_WINDOW, off, none);
    for _ in 0..60 {
        run_frame(&mut app, &ctx);
    }
    press(&mut app, &ctx, "Pause");
    assert!(!says(&mut app, &ctx, "Pause for 15 minutes?"), "answered");
    use quantick_paper::plugin_api::Answer::Refuse;
    let standing = app.active_tab().paper.account().entry_standing();
    assert!(matches!(standing, Refuse(_)), "{standing:?}");
}
