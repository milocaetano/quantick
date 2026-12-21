use super::*;

/// Where a capture's time actually goes, scope by scope.
///
/// The whole-capture guard says whether the total fits; it cannot say what
/// to shrink when it does not. This times each registered scope on its own
/// over the same loaded workspace, so a budget decision is made against
/// measurements instead of a guess about which projection is expensive.
///
/// Reading only, so it is `#[ignore]`d: it asserts nothing, and the numbers
/// it prints are worth having on the record when a scope is added.
#[test]
#[ignore]
fn observer_per_scope_capture_cost() {
    const MEASURED: usize = 200;

    let (app, _commands) = loaded_observer_workspace(2_000);
    let mut registry = crate::control::standard_registry().unwrap();
    let scope_ids = registry
        .descriptors()
        .map(|descriptor| descriptor.scope_id.clone())
        .collect::<Vec<_>>();
    let instance = observer_instance();
    for scope in scope_ids {
        let one = [scope.clone()];
        for _ in 0..25 {
            drop(registry.capture(&app, &instance, &one).unwrap());
        }
        let mut elapsed = Vec::with_capacity(MEASURED);
        for _ in 0..MEASURED {
            drop(registry.capture(&app, &instance, &one).unwrap());
            elapsed.push(registry.performance().last_capture_us);
        }
        elapsed.sort_unstable();
        let median = elapsed[elapsed.len() / 2];
        let worst = *elapsed.last().unwrap();
        println!(
            "CONTROL_SCOPE_COST {{\"scope\":\"{scope}\",\"median_us\":{median},\"worst_us\":{worst}}}"
        );
    }
}

#[test]
fn observer_core_capture_stays_within_the_ui_budget() {
    // The always-on guard counts the heap work the UI budget exists to
    // bound, so the result cannot depend on the host. Time stays with the
    // gateway's elapsed guard in production: a slowdown that allocates
    // nothing new does not fail this test.
    measure_core_capture_heap().assert_within(
        "core capture",
        CORE_CAPTURE_MAX_ALLOCS,
        CORE_CAPTURE_MAX_ALLOC_BYTES,
    );
}

#[test]
fn gateway_exit_shutdown_removes_discovery() {
    use quantick_control::error::codes;

    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(1);
    let directory = gateway_test_directory("exit");
    let descriptor_path = enable_test_gateway(&mut app, &ctx, &directory, 4);
    let descriptor: quantick_control::descriptor::InstanceDescriptor =
        serde_json::from_slice(&std::fs::read(&descriptor_path).unwrap()).unwrap();

    eframe::App::on_exit(&mut app, None);
    assert!(!descriptor_path.exists(), "exit removes discovery");
    assert!(
        app.control
            .control_access
            .as_ref()
            .expect("control access is installed")
            .is_disabled_for_test()
    );
    let error =
        quantick_control_local::client::LocalClient::connect(descriptor, &gateway_test_options())
            .unwrap_err();
    assert_eq!(error.code.as_str(), codes::INSTANCE_GONE);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn observer_max_chart_window_capture_stays_within_the_ui_budget() {
    // Counted heap work, for the reason the core capture guard gives.
    measure_max_chart_window_capture_heap().assert_within(
        "maximum chart-window capture",
        MAX_CHART_WINDOW_CAPTURE_MAX_ALLOCS,
        MAX_CHART_WINDOW_CAPTURE_MAX_ALLOC_BYTES,
    );
}

/// Criteria 1 and 2 of roadmap 5.4: an agent explains the running session
/// from a bundle alone, without a picture of the window, and the events it
/// carries continue through the very cursor `events.read` takes.
///
/// Everything here goes over the loopback socket into the running instance:
/// capture, manifest, paged read, reassembly, digest. What a bundle omits
/// and redacts is `evidence_tests`'; this is the window filling it.
#[test]
fn an_evidence_bundle_explains_the_session_without_an_image_and_its_events_keep_reading() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(12);
    run_frame(&mut app, &ctx);
    let (directory, mut client) = evidence_gateway(&mut app, &ctx, "explains", true, 8);
    let descriptor_path = (app.control.control_access.as_ref())
        .and_then(crate::control::ControlAccess::descriptor_path_for_test)
        .expect("the gateway published discovery");
    let descriptor: serde_json::Value =
        serde_json::from_slice(&std::fs::read(descriptor_path).unwrap()).unwrap();
    let token = descriptor["bearer_token"].as_str().expect("a bearer token");
    // Focus moves the journal records, so it holds more than the page asked.
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    app.active_tab_mut().focus = PaneSide::Flow;
    run_frame(&mut app, &ctx);

    let input = serde_json::json!({ "scopes": EVIDENCE_TEST_SCOPES, "event_limit": 1 });
    let response = remote_call(&mut app, &ctx, &mut client, "evidence.capture", input);
    let manifest = success_result(&response);
    assert!(
        manifest["screenshot"].is_null(),
        "nothing was rasterised and the manifest does not pretend otherwise"
    );
    let bytes = read_evidence_bundle(&mut app, &ctx, &mut client, &manifest);
    assert_eq!(
        quantick_control::canonical::raw_digest(&bytes),
        manifest["content_digest"].as_str().unwrap(),
        "the chunks are byte runs of the canonical text the manifest hashed"
    );
    assert!(
        !String::from_utf8_lossy(&bytes).contains(token),
        "the bearer token never reaches a bundle"
    );
    let document: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

    // Who and what: instance, session, build, host, one capture revision.
    for key in ["instance_id", "session_id", "capture_revision"] {
        assert_eq!(document[key], manifest[key], "{key}");
    }
    let environment = &document["environment"];
    let system = &environment["system"];
    assert_eq!(system["application"], "quantick");
    assert_eq!(system["application_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(system["target_os"], std::env::consts::OS);
    assert!(system["control_protocol_version"].as_u64().unwrap() >= 1);
    assert_eq!(environment["graphics_backend"], "glow");
    assert!(environment["process_uptime_ms"].as_i64().unwrap() >= 0);

    // The session itself, all at one revision.
    let scopes = &document["snapshot"]["scopes"];
    for scope in EVIDENCE_TEST_SCOPES {
        assert!(
            scopes[scope].is_object(),
            "{scope} is missing from the bundle"
        );
    }
    let feed = &scopes["feed.status"]["value"]["tabs"][0];
    assert_eq!(feed["active_symbol"], "TESTUSDT");
    let bars = &scopes["chart.summary"]["value"]["panes"][0]["closed_bar_count"];
    assert!(bars.as_str().is_some_and(|count| count != "0"), "{bars}");
    let controls = scopes["scene.controls"]["value"]["controls"].as_array();
    assert!(controls.is_some_and(|controls| !controls.is_empty()));

    // Criterion 2: the page the caller sized came with it, and its cursor
    // keeps reading the same journal.
    let events = &document["events"];
    assert_eq!(events["events"].as_array().map(Vec::len), Some(1));
    let sequence = |page: &serde_json::Value| {
        page["next_cursor"]["next_sequence"]
            .as_str()
            .and_then(|sequence| sequence.parse::<u64>().ok())
            .expect("a cursor names its next sequence")
    };
    assert!(sequence(events) > 2, "the journal held more than the page");
    let cursor = serde_json::json!({ "cursor": events["next_cursor"] });
    let continued = remote_call(&mut app, &ctx, &mut client, "events.read", cursor);
    assert!(sequence(&success_result(&continued)) >= sequence(events));

    close_test_gateway(&mut app, &ctx, &directory);
}

/// Evidence costs an idle frame nothing: with the tier granted and nothing
/// asked, no frame is asked to rasterise. Then two captures park, and the
/// frames that publish images have spent their request budget before the
/// service runs, as a loaded machine's do. An image lives for its frame
/// alone, so the first capture claims it there, whatever the frame spent
/// (#413, #416, #417); the one still parked asks for the next frame and
/// claims that. Each answer carries its own image, never reported as
/// undelivered.
#[test]
fn parked_captures_claim_images_in_spent_frames_and_idle_frames_ask_for_none() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(6);
    run_frame(&mut app, &ctx);
    let (directory, mut client) = evidence_gateway(&mut app, &ctx, "image-over-budget", true, 4);
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    let access = app.control.control_access.as_ref().expect("installed");
    assert_eq!(access.awaiting_screenshot_for_test(), 0);
    assert!(
        !access.screenshot_armed_for_test(),
        "an idle frame asks for no image"
    );

    let sent: Vec<_> = (0..2)
        .map(|_| {
            client
                .send(
                    "evidence.capture",
                    serde_json::json!({ "scopes": ["scene.controls"], "screenshot": true }),
                )
                .expect("the request is sent")
        })
        .collect();
    let deadline = std::time::Instant::now() + GATEWAY_TEST_WAIT;
    // Both must be parked at once. The helper returns on the first frame once
    // one is, so this loop sleeps too, or its back-to-back frames would starve
    // the reader thread the second request still has to cross.
    while run_frames_until_capture_parks(&mut app, &ctx) < 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "both captures did not park within {GATEWAY_TEST_WAIT:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    let mut access = app.control.control_access.take().expect("installed");
    access.publish_screenshot_for_test(&mut app, test_screenshot(320, 200));
    access.begin_frame_over_budget_for_test(&mut app, &|| ctx.request_repaint());
    let (parked, armed) = (
        access.awaiting_screenshot_for_test(),
        access.screenshot_armed_for_test(),
    );
    assert_eq!(parked, 1, "the first capture claimed the frame's image");
    assert!(armed, "the capture still parked asks for the next frame");
    access.publish_screenshot_for_test(&mut app, test_screenshot(320, 200));
    access.begin_frame_over_budget_for_test(&mut app, &|| ctx.request_repaint());
    let parked = access.awaiting_screenshot_for_test();
    app.control.control_access = Some(access);
    assert_eq!(parked, 0, "and claims that frame when it arrives");

    // Two response workers encode the two bundles, so the answers can arrive
    // in either order; each is matched to its own request.
    let mut answered = Vec::new();
    for _ in 0..sent.len() {
        let response = client.read().expect("the gateway answered");
        assert!(sent.contains(&response.request_id));
        assert!(!answered.contains(&response.request_id), "answered once");
        answered.push(response.request_id.clone());
        let manifest = success_result(&response);
        assert_eq!(
            manifest["screenshot"]["capture_revision"], manifest["capture_revision"],
            "each capture carries its own image, stamped with its own revision"
        );
        let undelivered = serde_json::json!({
            "subject": "screenshot",
            "reason": "frame_not_delivered"
        });
        assert!(
            !manifest["coverage"]["not_captured"]
                .as_array()
                .expect("the coverage lists what is missing")
                .contains(&undelivered),
            "a delivered frame is never reported as undelivered"
        );
    }

    close_test_gateway(&mut app, &ctx, &directory);
}

/// Reproducible application-frame comparison for control-plane PRs.
///
/// This is ignored because timing assertions do not belong in CI. Run the
/// exact test on `origin/main` and the candidate branch on the same host,
/// alternating order between samples. The normal frame never calls the
/// observer registry; this workload makes any accidental docking cost
/// visible while live batches are continuously drained and painted.
#[test]
#[ignore = "manual shared-host APP_HEALTH_SUMMARY comparison"]
fn control_idle_dense_replay_benchmark() {
    const WARMUP_FRAMES: u64 = 30;
    const MEASURED_FRAMES: u64 = 600;
    const TRADES_PER_FRAME: u64 = 64;

    let ctx = egui::Context::default();
    let (mut app, events, _commands, _book) = test_app();
    app.active_tab_mut()
        .flow_pane
        .spec
        .retain(crate::state::BarSpec::Tick(16));
    app.active_tab_mut().apply_spec_changes();
    app.active_tab_mut().apply_spec_changes();
    events
        .try_send(FeedEvent::Backfilled((1..=8_000).map(trade).collect()))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);

    let mut next_trade = 8_001;
    for _ in 0..WARMUP_FRAMES {
        let after = next_trade + TRADES_PER_FRAME;
        events
            .try_send(FeedEvent::LiveBatch(
                (next_trade..after).map(trade).collect(),
            ))
            .unwrap();
        next_trade = after;
        run_frame(&mut app, &ctx);
    }

    let started = Instant::now();
    let mut frame_cpu_ms = Vec::with_capacity(MEASURED_FRAMES as usize);
    for _ in 0..MEASURED_FRAMES {
        let after = next_trade + TRADES_PER_FRAME;
        events
            .try_send(FeedEvent::LiveBatch(
                (next_trade..after).map(trade).collect(),
            ))
            .unwrap();
        next_trade = after;
        let frame_started = Instant::now();
        run_frame(&mut app, &ctx);
        frame_cpu_ms.push(frame_started.elapsed().as_secs_f64() * 1_000.0);
    }
    let elapsed = started.elapsed().as_secs_f64();
    frame_cpu_ms.sort_by(f64::total_cmp);
    let average = frame_cpu_ms.iter().sum::<f64>() / frame_cpu_ms.len() as f64;
    let p99_index = (frame_cpu_ms.len() * 99).div_ceil(100).saturating_sub(1);
    let p99 = frame_cpu_ms[p99_index];
    let worst = *frame_cpu_ms.last().unwrap();
    let trades_per_second = MEASURED_FRAMES as f64 * TRADES_PER_FRAME as f64 / elapsed;
    println!(
        "CONTROL_IDLE_DENSE_REPLAY {{\"frame_cpu_ms\":{average:.6},\"frame_p99_ms\":{p99:.6},\"frame_worst_ms\":{worst:.6},\"feed_arrival_ms\":{:?},\"trades_per_s\":{trades_per_second:.3},\"frames\":{MEASURED_FRAMES},\"trades_per_frame\":{TRADES_PER_FRAME}}}",
        app.active_tab().link.trade_arrival_ms()
    );
}

/// The window's attention adapter puts a toast on the toast lane and a popup
/// in the popup, each attributed and neither on the other's lane; and it
/// reports every refused agent sound, not only the first of a run, leaving
/// the trader's alarm-failure state alone: that state decides whether the
/// *alarm* toast shows, and an assistant's call is not an alarm.
#[test]
fn the_window_attention_adapter_routes_lanes_and_leaves_the_alarm_state() {
    struct Refusing;
    impl quantick_alerts::delivery::AlertSink for Refusing {
        fn play(&mut self, _cues: &[quantick_strategy::sound::Cue]) -> Result<(), &'static str> {
            Err("no audio output device could be opened")
        }
    }
    let (mut app, _commands) = app_with_history(4);
    let mut access = crate::control::new_access();
    let actor = crate::app::control_host::tests::fake::FakeWindow::assistant();
    let toast = serde_json::json!({ "message": "hello" });
    crate::control::invoke_action(&mut app, &mut access, &actor, "notify.toast", toast)
        .expect("a toast within budget is raised");
    assert!(app.surfaces.agent_popup.model_state.pending().is_none());
    let popup = serde_json::json!({ "message": "look at the bid" });
    crate::control::invoke_action(&mut app, &mut access, &actor, "notify.popup", popup)
        .expect("a popup within budget is raised");
    let shown = (app.surfaces.agent_popup.model_state.pending()).expect("the popup is open");
    assert_eq!(
        (shown.message.as_str(), shown.author.as_str()),
        ("look at the bid", "fake assistant (agent)")
    );
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("hello — fake assistant (agent)"),
        "the toast is attributed, and a popup posts nothing to its lane"
    );

    app.audio.alerts = Box::new(Refusing);
    for call in 0..2 {
        assert_eq!(
            quantick_control_handlers::lend::Lend::<quantick_control_handlers::notify::Notify>::lend(
                app.as_window()
            )
                .sound_alert()
                .as_deref(),
            Some("no audio output device could be opened"),
            "call {call} must report the refusal, not claim it was heard"
        );
    }
    assert_eq!(
        app.audio.alert_failure, None,
        "an agent's sound call must not mark the trader's alarm as already reported"
    );
}
