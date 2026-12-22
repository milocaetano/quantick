//! Native chart and stdio MCP both use the window's conversation.
use super::*;
use crate::panel_test_support::TestPass as _;
use quantick_control::error::ControlError;
use quantick_shell_runtime::strategy_describe::Worker;
use quantick_ui_model::strategy_describe::{Command, Intent, Phase, Status};
use serde_json::{Value, json};
mod http;
mod mcp;

/// The window's dispatch, for the intents no control call sends.
trait Dispatch {
    fn dispatch(&mut self, intent: Intent) -> Result<Status, ControlError>;
}
impl Dispatch for QuantickApp {
    fn dispatch(&mut self, intent: Intent) -> Result<Status, ControlError> {
        super::strategy_describe_wiring::dispatch(
            &mut self.surfaces.strategy_describe,
            &mut self.runtime.tabs,
            intent,
        )
    }
}

const ORACLE: &str = include_str!("../../../../pine/tests/fixtures/alarms/renko_poc_flip.pine");
fn configured(endpoint: &str, key: &str) -> Worker {
    let dir = crate::scratch::ScratchDir::new("strategy-config");
    let path = dir.join("feeds.toml");
    let mut table: toml::Table = toml::from_str(quantick_stores::config::EMBEDDED_DEFAULT).unwrap();
    let section = format!(
        "enabled=true\nprovider='openai-compatible'\nmodel='fixture'\nendpoint='{endpoint}'\n{key}"
    );
    table.insert(
        "strategy_describe".into(),
        toml::Value::Table(toml::from_str(&section).unwrap()),
    );
    std::fs::write(&path, toml::to_string(&table).unwrap()).unwrap();
    let symbols = crate::store_home::path(quantick_stores::symbols_file::SYMBOLS_FILE);
    Worker::load_config(Some(&path), &symbols, |name| {
        (name == "TEST_KEY").then(|| "fixture-credential".into())
    })
    .unwrap()
    .2
}
fn app_with_worker(worker: Worker) -> QuantickApp {
    app_with_history_and_launch(
        0,
        AppLaunch {
            describe: worker,
            ..Default::default()
        },
    )
    .0
}
fn panels(app: &mut QuantickApp, ctx: &egui::Context) -> egui::FullOutput {
    run_frame(app, ctx);
    let pos = app
        .chrome
        .title_bar
        .control_rect(quantick_control_wire::window_menu::KEBAB_CONTROL)
        .unwrap()
        .center();
    click_sized(app, ctx, TEST_WINDOW, pos);
    let output = run_frame(app, ctx);
    click_sized(
        app,
        ctx,
        TEST_WINDOW,
        painted_text_center(&output, "Panels").unwrap(),
    );
    run_frame(app, ctx)
}
fn wait_phase(app: &mut QuantickApp, ctx: &egui::Context, phase: Phase) {
    let deadline = std::time::Instant::now() + GATEWAY_TEST_WAIT;
    loop {
        run_frame(app, ctx);
        let status = &app.surfaces.strategy_describe.model_state.status;
        if status.phase == phase {
            break;
        }
        assert!(
            status.phase != Phase::Failed && std::time::Instant::now() < deadline,
            "waiting for {phase:?}: {status:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
fn grant(app: &mut QuantickApp) {
    grant_annotate_for_test(
        app,
        "all-reads,observe.user_text,annotate,annotate.script,annotate.strategy_describe",
    );
}
#[test]
fn config_gates_entry_and_requests() {
    let fixture = http::provider(vec![]);
    let mut app = app_with_worker(Worker::default());
    let ctx = egui::Context::default();
    let view = panels(&mut app, &ctx);
    assert!(painted_text_center(&view, "Describe a strategy...").is_none());
    let refused = app
        .dispatch(Intent::Command(Command::Submit {
            revision: 0,
            text: "ring".into(),
        }))
        .unwrap_err();
    assert_eq!(
        refused.context.details.unwrap()["reason_code"],
        "strategy.describe_unavailable"
    );
    grant(&mut app);
    let directory = gateway_test_directory("describe-disabled");
    enable_test_gateway(&mut app, &ctx, &directory, 8);
    let mut client = mcp::Client::start(&mut app, &ctx, &directory, "annotator");
    client.availability(&mut app, &ctx, false);
    let result = client.call(&mut app, &ctx, "read", json!({}), "");
    assert_eq!(result["result"]["phase"], "unavailable", "{result}");
    let refused = client.call(
        &mut app,
        &ctx,
        "submit",
        json!({"revision":"0","text":"ring"}),
        "disabled",
    );
    assert_eq!(
        refused["error"]["code"], "control.capability_unavailable",
        "{refused}"
    );
    assert!(
        refused
            .to_string()
            .contains("strategy.describe_unavailable")
    );
    let mut enabled = app_with_worker(configured(&fixture.endpoint, "key_env='TEST_KEY'"));
    let view = panels(&mut enabled, &egui::Context::default());
    assert!(painted_text_center(&view, "Describe a strategy...").is_some());
    assert!(fixture.requests.lock().unwrap().is_empty());
}

#[test]
fn menu_open_rejection_is_visible_and_inert() {
    let fixture = http::provider(vec![]);
    let mut app = app_with_worker(configured(&fixture.endpoint, "key='ETHUSDT'"));
    let dir = crate::scratch::ScratchDir::new("describe-rejected-open");
    app.surfaces.strategy_describe.view.library = Some(dir.to_path_buf());
    let ctx = egui::Context::default();
    let click_entry = |app: &mut QuantickApp| {
        let menu = panels(app, &ctx);
        let entry = painted_text_center(&menu, "Describe a strategy...").unwrap();
        click_sized(app, &ctx, TEST_WINDOW, entry);
        // A newly opened egui area takes a layout pass before its text paints.
        run_frame(app, &ctx);
        run_frame(app, &ctx)
    };

    let accepted = click_entry(&mut app);
    assert!(painted_text_center(&accepted, "Send").is_some());
    let opened = app.dispatch(Intent::Command(Command::Read)).unwrap();
    assert_eq!(opened.phase, Phase::Ready);
    let prior = app
        .dispatch(Intent::Command(Command::Cancel {
            revision: opened.revision,
        }))
        .unwrap();
    let _market = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let rejected = click_entry(&mut app);
    let message = "Input contains the provider credential";
    assert_eq!(app.surfaces.toast.model_state.message(), Some(message));
    assert!(painted_text_center(&rejected, message).is_some());
    assert_eq!(app.dispatch(Intent::Command(Command::Read)).unwrap(), prior);

    assert!(fixture.requests.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    assert!(
        app.active_tab()
            .core
            .market
            .strategies
            .script_readings()
            .is_empty()
    );
}

#[test]
fn keyboard_shortcuts_remain_available_outside_the_focused_chat_edit() {
    let fixture = http::provider(vec![]);
    let mut app = app_with_worker(configured(&fixture.endpoint, "key='fixture-credential'"));
    let ctx = egui::Context::default();
    app.dispatch(Intent::Command(Command::Open)).unwrap();
    run_frame(&mut app, &ctx);
    let field = egui::Id::unique("strategy_describe").with("message");
    ctx.memory_mut(|memory| memory.request_focus(field));
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![
            egui::Event::Text("Ring at close".into()),
            key_press(egui::Key::F10),
        ],
    );
    // egui 0.38's edit still paints its hint on the pass its first text arrives.
    let output = run_frame(&mut app, &ctx);
    assert!(painted_text_center(&output, "Ring at close").is_some());
    assert!(
        !app.chrome.window_menu.open,
        "typing must shield global shortcuts"
    );

    ctx.memory_mut(|memory| memory.surrender_focus(field));
    run_frame(&mut app, &ctx);
    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::F10)]);
    assert!(
        app.chrome.window_menu.open,
        "unfocused chat must preserve chart shortcuts"
    );
}

/// A held Shift or Ctrl is no keystroke: the chat stays open and keeps the keys.
#[test]
fn chat_stays_open_and_typing_under_held_shift_and_ctrl() {
    let fixture = http::provider(vec![]);
    let mut app = app_with_worker(configured(&fixture.endpoint, "key='fixture-credential'"));
    let ctx = egui::Context::default();
    app.dispatch(Intent::Command(Command::Open)).unwrap();
    run_frame(&mut app, &ctx);
    let field = egui::Id::unique("strategy_describe").with("message");
    ctx.memory_mut(|memory| memory.request_focus(field));
    let phase = app.surfaces.strategy_describe.model_state.status.phase;
    hold_shift_then_ctrl(&mut app, &ctx);
    assert_eq!(
        app.surfaces.strategy_describe.model_state.status.phase,
        phase
    );
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![egui::Event::Text("Ring at close".into())],
    );
    let output = run_frame(&mut app, &ctx);
    assert!(
        painted_text_center(&output, "Ring at close").is_some(),
        "typing still lands"
    );
    assert!(
        ctx.memory(|memory| memory.has_focus(field)),
        "the chat kept the keys"
    );
}

#[test]
fn literal_key_is_rejected_at_native_send_without_losing_the_chat() {
    let fixture = http::provider(vec![]);
    let mut app = app_with_worker(configured(&fixture.endpoint, "key='fixture-credential'"));
    let ctx = egui::Context::default();
    let output = panels(&mut app, &ctx);
    let entry = painted_text_center(&output, "Describe a strategy...").unwrap();
    click_sized(&mut app, &ctx, TEST_WINDOW, entry);
    let clean = app.dispatch(Intent::Command(Command::Read)).unwrap();
    assert_eq!(clean.phase, Phase::Ready);
    run_frame(&mut app, &ctx);
    ctx.memory_mut(|m| m.request_focus(egui::Id::unique("strategy_describe").with("message")));
    let output = run_frame_with_events(
        &mut app,
        &ctx,
        vec![egui::Event::Text("pasted fixture-credential".into())],
    );
    let send = painted_text_center(&output, "Send").unwrap();
    click_sized(&mut app, &ctx, TEST_WINDOW, send);
    run_frame(&mut app, &ctx);
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("Input contains the provider credential")
    );
    assert_eq!(app.dispatch(Intent::Command(Command::Read)).unwrap(), clean);
    assert!(fixture.requests.lock().unwrap().is_empty());
}

#[test]
fn sibling_presentation_keeps_pending_work_and_transferring_the_tab_rebinds_its_dialog() {
    use super::super::native_windows;
    use quantick_ui_model::strategy_describe::{Effects, Reply};
    use quantick_workspace::arrangement::{
        TabId,
        windows::{TransferTarget, WindowId},
    };
    let fixture = http::provider(vec![]);
    let mut app = app_with_worker(configured(&fixture.endpoint, "key='fixture-credential'"));
    let _second = adopt_second_tab(&mut app, "ETHUSDT");
    let mut h = app_harness(app, TEST_WINDOW);
    // Raw passes from here on: no harness step may follow, its input is stale.
    let (ctx, app) = (h.ctx.clone(), h.state_mut());
    let pinned = TabId(app.runtime.tabs.active_id());
    let opened = app.dispatch(Intent::Command(Command::Open)).unwrap();
    // Hold the issued effect at the transport boundary until after a focus change.
    let effect = quantick_ui_model::strategy_describe::update(
        &mut app.surfaces.strategy_describe.model_state,
        Intent::Command(Command::Submit {
            revision: opened.revision,
            text: "Alert at close".into(),
        }),
    );
    let Effects::Request(request) = effect else {
        panic!("expected a pending request")
    };
    let child = app
        .runtime
        .tabs
        .transfer_tab(pinned, TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    let paint = |app: &mut QuantickApp, window, events| {
        let id = native_windows::viewport(window);
        let mut input = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, TEST_WINDOW)),
            events,
            ..Default::default()
        };
        input.viewports.entry(id).or_default();
        let now = frame_instant(&ctx);
        ctx.test_pass(input, |ctx| {
            ctx.root_ui(|ui| native_windows::paint(app, ui, window, now))
        })
    };
    paint(app, child, vec![]);
    let dialog = paint(app, child, vec![]);
    assert!(painted_text_center(&dialog, "Waiting for the provider").is_some());
    let sibling = paint(app, WindowId::ROOT, vec![key_press(egui::Key::F10)]);
    assert!(painted_text_center(&sibling, "Waiting for the provider").is_none());
    assert!(
        app.chrome.window_menu.open,
        "sibling chart keeps its shortcut"
    );
    let read = app.dispatch(Intent::Command(Command::Read)).unwrap();
    assert_eq!(
        (read.phase, read.revision),
        (Phase::Waiting, request.revision)
    );
    let root = WindowId::ROOT;
    app.runtime
        .tabs
        .transfer_tab(pinned, TransferTarget::Window(root), 0)
        .unwrap();
    paint(app, root, vec![]);
    assert_eq!(
        app.surfaces.strategy_describe.view.viewport,
        native_windows::viewport(root)
    );
    let child = app
        .runtime
        .tabs
        .transfer_tab(pinned, TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    paint(app, child, vec![]);
    app.runtime.tabs.focus_window(root).unwrap();
    let cancelled = app.dispatch(Intent::Command(Command::Read)).unwrap();
    assert_eq!(cancelled.phase, Phase::Cancelled);
    let late = app
        .dispatch(Intent::Replied {
            revision: request.revision,
            reply: Ok(Reply::Question("Late".into())),
        })
        .unwrap();
    assert_eq!(late, cancelled);
    assert!(fixture.requests.lock().unwrap().is_empty());
}

#[test]
fn named_calls_share_ui_state_and_retry_safely() {
    let fixture = http::provider(vec![json!({"source":ORACLE,"summary":"Alarm preview"})]);
    let mut app = app_with_worker(configured(&fixture.endpoint, "key_env='TEST_KEY'"));
    let dir = crate::scratch::ScratchDir::new("describe-mcp");
    app.surfaces.strategy_describe.view.library = Some(dir.to_path_buf());
    let ctx = egui::Context::default();
    let directory = gateway_test_directory("describe-authorized");
    grant(&mut app);
    enable_test_gateway(&mut app, &ctx, &directory, 8);
    let mut denied = mcp::Client::start(&mut app, &ctx, &directory, "observer");
    for (op, payload) in [
        ("open", json!({})),
        ("read", json!({})),
        ("submit", json!({"revision":"0","text":"alarm"})),
        ("cancel", json!({"revision":"0"})),
        ("save", json!({"revision":"0","id":"my.pine"})),
    ] {
        let result = denied.call(&mut app, &ctx, op, payload, op);
        assert_eq!(
            result["error"]["code"], "control.permission_denied",
            "{op}: {result}"
        );
    }
    drop(denied);
    let mut client = mcp::Client::start(&mut app, &ctx, &directory, "annotator");
    client.availability(&mut app, &ctx, true);
    let opened = client.call(&mut app, &ctx, "open", json!({}), "open");
    assert_eq!(opened["result"]["phase"], "ready", "{opened}");
    let revision = opened["result"]["revision"].clone();
    let sensitive = json!({"revision":revision,"text":"pasted fixture-credential"});
    let refused = client.call(
        &mut app,
        &ctx,
        "submit",
        sensitive.clone(),
        "rejected-submit",
    );
    assert_eq!(
        refused["error"]["message"],
        "Input contains the provider credential"
    );
    assert!(!refused.to_string().contains("fixture-credential"));
    assert_eq!(
        client.call(&mut app, &ctx, "submit", sensitive, "rejected-submit")["error"],
        refused["error"]
    );
    assert_eq!(
        client.call(&mut app, &ctx, "read", json!({}), "")["result"],
        opened["result"]
    );
    assert!(fixture.requests.lock().unwrap().is_empty());
    let input = json!({"revision":revision,"text":"Alert on a confirmed reversal"});
    let sent = client.call(&mut app, &ctx, "submit", input.clone(), "send");
    assert_eq!(sent["result"]["phase"], "waiting", "{sent}");
    assert_eq!(
        client.call(&mut app, &ctx, "submit", input, "send")["result"],
        sent["result"]
    );
    wait_phase(&mut app, &ctx, Phase::Preview);
    let read = client.call(&mut app, &ctx, "read", json!({}), "");
    assert_eq!(
        read["result"]["summary"],
        app.surfaces
            .strategy_describe
            .model_state
            .status
            .draft
            .as_ref()
            .unwrap()
            .summary
    );
    let sensitive = json!({"revision":read["result"]["revision"],"id":"fixture-credential.pine"});
    let refused = client.call(&mut app, &ctx, "save", sensitive, "rejected-save");
    assert_eq!(
        refused["error"]["message"],
        "Input contains the provider credential"
    );
    assert!(!refused.to_string().contains("fixture-credential"));
    assert_eq!(
        client.call(&mut app, &ctx, "read", json!({}), "")["result"],
        read["result"]
    );
    assert!(
        app.active_tab()
            .core
            .market
            .strategies
            .script_readings()
            .is_empty()
    );
    assert!(!dir.join("fixture-credential.pine").exists());
    let input = json!({"revision":read["result"]["revision"],"id":"mcp.pine"});
    let saved = client.call(&mut app, &ctx, "save", input.clone(), "save");
    assert_eq!(saved["result"]["saved_id"], "mcp.pine", "{saved}");
    assert_eq!(
        client.call(&mut app, &ctx, "save", input, "save")["result"],
        saved["result"]
    );
    let opened = client.call(&mut app, &ctx, "open", json!({}), "another");
    let cancel = json!({"revision":opened["result"]["revision"]});
    let cancelled = client.call(&mut app, &ctx, "cancel", cancel.clone(), "cancel");
    assert_eq!(cancelled["result"]["phase"], "cancelled");
    assert_eq!(
        client.call(&mut app, &ctx, "cancel", cancel, "cancel")["result"],
        cancelled["result"]
    );
    assert_eq!(fixture.requests.lock().unwrap().len(), 1);
    assert_eq!(
        app.active_tab()
            .core
            .market
            .strategies
            .script_readings()
            .len(),
        2
    );
}

#[test]
fn a_command_clicked_off_the_focused_pass_waits_for_one() {
    let fixture = http::provider(vec![]);
    let mut view = crate::surfaces::strategy_describe::View::default();
    view.worker = configured(&fixture.endpoint, "key_env='TEST_KEY'");
    let cancel = Command::Cancel { revision: 3 };
    assert_eq!(view.send(Some(cancel.clone())), None);
    view.ready = true;
    assert_eq!(view.send(None), Some(Intent::Send(cancel)));
    assert_eq!(view.send(None), None);
}
