//! The Discipline window reaches the lock from the window: the menu row opens
//! it on the rules the next session starts with, and its Lock now and Save
//! are the hand's `trade.lock.lock_now` and `trade.lock.set`. What an edit
//! decides is `quantick_paper::trading_lock`'s, tested there; how an answer
//! settles the form is `quantick_ui_model::discipline`'s.

use quantick_control_wire::trade_lock::{CHANGED_EVENT_KIND, RESTORED_EVENT_KIND};
use quantick_paper::trading_lock::store::{HostedLock, beside, load_rules, save_rules};
use quantick_paper::trading_lock::{LockMode, LockRulesState, Preset};
use quantick_shell_runtime::hand_calls::Hand as _;

use super::*;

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

/// The strip at the top of the chart, once it is painted.
fn strip(app: &mut QuantickApp, ctx: &egui::Context, size: egui::Vec2) -> Option<egui::Rect> {
    for _ in 0..3 {
        run_frame_at(app, ctx, size);
    }
    area(ctx, "lock_strip")
}

fn area(ctx: &egui::Context, id: &str) -> Option<egui::Rect> {
    let id = egui::Id::unique(id);
    ctx.memory(|memory| {
        let layer = egui::LayerId::new(egui::Order::Middle, id);
        (memory.areas().is_visible(&layer)).then(|| memory.area_rect(id))?
    })
}

fn say(app: &mut QuantickApp) {
    let message = quantick_paper::plugin_api::notices::Message {
        from: "lock script",
        text: "Mini index risk: Risk too high: 420 points to the low of five bars".to_owned(),
        level: quantick_paper::plugin_api::notices::Level::Block,
    };
    app.active_tab_mut()
        .paper
        .say_on_strip(message, Instant::now());
}

#[test]
fn a_lock_scripts_message_is_on_its_own_chart_below_buy_and_sell_in_a_wide_and_a_narrow_window() {
    for size in [TEST_WINDOW, MIN_WINDOW] {
        let (app, _commands) = app_with_history(4);
        let mut h = app_harness(app, TEST_WINDOW);
        let _second = open_second_tab_on(&mut h, "ETHUSDT");
        let mut app = h.into_state();
        let ctx = egui::Context::default();
        assert_eq!(strip(&mut app, &ctx, size), None, "nothing said");
        say(&mut app);
        let shown = strip(&mut app, &ctx, size).expect("painted");
        let pane = app.active_tab().focused_pane().frame.chart_area;
        let top = pane.expect("a chart").top;
        assert!(shown.top() >= top && shown.width() > 100.0, "{shown}");
        assert!(shown.right() <= size.x, "{shown}");
        let id = egui::Id::unique("toolbar_buy_response");
        let buy = ctx.data(|data| data.get_temp::<egui::Id>(id));
        if let Some(buy) = buy.and_then(|id| ctx.read_response(id)) {
            assert!(!shown.intersects(buy.rect), "{shown} over {}", buy.rect);
        }
        let speaker = app.runtime.tabs.active_index();
        app.runtime.tabs.select(1 - speaker);
        assert_eq!(strip(&mut app, &ctx, size), None, "another chart");
    }
}

#[test]
fn a_lock_scripts_message_goes_below_the_banner_of_rules_that_do_not_read() {
    let dir = crate::scratch::ScratchDir::new("discipline-strip-banner");
    let (mut app, ctx) = broken_rules(dir.path(), App::Takes);
    app.chrome.discipline = None;
    run_frame(&mut app, &ctx);
    say(&mut app);
    let shown = strip(&mut app, &ctx, TEST_WINDOW).expect("painted");
    let banner = area(&ctx, "lock-unreadable").expect("the banner stands");
    assert!(!shown.intersects(banner), "{shown} over {banner}");
    assert!(says(&mut app, &ctx, "Mini index risk"));
}
