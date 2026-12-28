//! The control launch hooks through real frames: what each hook does to the
//! journal, the chart and the evidence store once the app runs it. The hook
//! grammar is `quantick_control_host::launch`'s, the grants the gateway's;
//! each case is a hook table fed through `fixed_env`, never the process
//! environment.
use super::*;
use quantick_engine::bar_registry::definitions::TICK;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tracing_subscriber::prelude::*;

#[derive(Clone)]
pub(super) struct RecordedEvents(Arc<Mutex<Vec<BTreeMap<String, String>>>>);

impl Default for RecordedEvents {
    /// A recorder no parallel test can blind. `tracing` caches each callsite's
    /// interest for the whole process, and while one dispatcher is registered
    /// it asks only the default of the thread that hits the callsite first: a
    /// test with no subscriber caches `never`, and this recorder misses the
    /// event. A registered global fallback keeps two dispatchers alive while
    /// a recorder lives, so the interest is always taken over both.
    fn default() -> Self {
        static FALLBACK: std::sync::Once = std::sync::Once::new();
        FALLBACK.call_once(|| {
            let fallback = tracing::subscriber::NoSubscriber::default();
            _ = tracing::subscriber::set_global_default(fallback);
        });
        Self(Arc::default())
    }
}

/// A thread with no subscriber that hits a callsite first, as a parallel
/// test does, leaves the recorder still hearing it.
#[test]
fn a_recorder_hears_a_callsite_a_bare_thread_hit_first() {
    fn probe() {
        tracing::info!(target: "probe", event_code = "PROBE", "probe");
    }
    let recorded = RecordedEvents::default();
    let subscriber = tracing_subscriber::registry().with(recorded.clone());
    tracing::subscriber::with_default(subscriber, || {
        std::thread::spawn(probe).join().unwrap();
        probe();
    });
    assert_eq!(
        recorded.named("PROBE").len(),
        1,
        "the recorder saw its own event"
    );
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for RecordedEvents {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }
}

impl RecordedEvents {
    /// The recorded event codes out of `wanted`, in order, a repeat once.
    pub(super) fn order_of(&self, wanted: &[&str]) -> Vec<String> {
        let events = self.0.lock().unwrap();
        let codes = events.iter().filter_map(|fields| fields.get("event_code"));
        let mut order: Vec<_> = (codes.filter(|code| wanted.contains(&code.as_str())))
            .cloned()
            .collect();
        order.dedup();
        order
    }

    pub(super) fn named(&self, code: &str) -> Vec<BTreeMap<String, String>> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|fields| fields.get("event_code").is_some_and(|value| value == code))
            .cloned()
            .collect()
    }
}

fn local_read(app: &mut QuantickApp, name: &str, input: Value) -> Value {
    let mut access = app.control.control_access.take().unwrap();
    let result = access.invoke_local_read(app, name, input);
    app.control.control_access = Some(access);
    result.unwrap()
}

type Env = &'static [(&'static str, &'static str)];

fn captured_control_launch(env: Env) -> super::super::AppLaunch {
    super::super::AppLaunch {
        control: super::super::control_host::ControlLaunch::capture(fixed_env(env)),
        ..Default::default()
    }
}

fn events(app: &QuantickApp) -> Vec<Value> {
    app.control
        .control_access
        .as_ref()
        .unwrap()
        .journal()
        .read(1, 256, 1 << 20)
        .events
        .into_iter()
        .map(|event| serde_json::to_value(event).unwrap())
        .collect()
}

pub(super) fn hook_bundle(app: &mut QuantickApp, recorded: &RecordedEvents) -> Value {
    let captures = recorded.named("CONTROL_EVIDENCE_CAPTURED");
    let id = &captures.last().expect("the actual hook logged a capture")["evidence_id"];
    let mut bytes = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let mut input = json!({"evidence_id": id.trim_matches('"')});
        if !cursor.is_null() {
            input["cursor"] = cursor;
        }
        let page = local_read(app, "evidence.read", input);
        for chunk in page["page"]["items"].as_array().unwrap() {
            bytes.extend(decode_wire_base64(chunk["data"].as_str().unwrap()));
        }
        cursor = page["page"]["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    serde_json::from_slice(&bytes).unwrap()
}

const ALL_READS: (&str, &str) = ("QUANTICK_CONTROL_SCOPES", "all-reads");
const EVIDENCE_READS: (&str, &str) = ("QUANTICK_CONTROL_SCOPES", "all-reads,observe.evidence");
const SCREENSHOT_READS: (&str, &str) = (
    "QUANTICK_CONTROL_SCOPES",
    "all-reads,observe.evidence,observe.screenshot",
);
const EVIDENCE_WITH_IMAGE: (&str, &str) = ("QUANTICK_CONTROL_EVIDENCE", "all,screenshot");

const RECIPIENT_CASES: &[(&str, Env)] = &[
    ("F01", &[("QUANTICK_CONTROL_ACCESS", "screenshot")]),
    ("F03-empty", &[("QUANTICK_CONTROL_MARK", "1")]),
    ("F03-padded", &[("QUANTICK_CONTROL_MARK", " 1 ")]),
    ("F05", &[("QUANTICK_CONTROL_ANNOTATE", " alpha ")]),
    ("F06", &[("QUANTICK_CONTROL_ANNOTATE", "   ")]),
    ("F07-toast", &[("QUANTICK_CONTROL_NOTIFY", "toast:message")]),
    (
        "F07-popup",
        &[("QUANTICK_CONTROL_NOTIFY", "popup:hello:again")],
    ),
    ("F07-sound", &[("QUANTICK_CONTROL_NOTIFY", "sound:beep")]),
    ("F07-invalid", &[("QUANTICK_CONTROL_NOTIFY", "shout:loud")]),
    (
        "F08",
        &[EVIDENCE_READS, ("QUANTICK_CONTROL_EVIDENCE", "all")],
    ),
    ("F10", &[EVIDENCE_READS, EVIDENCE_WITH_IMAGE]),
    ("F11", &[SCREENSHOT_READS, EVIDENCE_WITH_IMAGE]),
    ("F12", &[SCREENSHOT_READS, EVIDENCE_WITH_IMAGE]),
    ("F13", &[SCREENSHOT_READS, EVIDENCE_WITH_IMAGE]),
    ("F14", &[SCREENSHOT_READS, EVIDENCE_WITH_IMAGE]),
    (
        "F15-refusal",
        &[
            ALL_READS,
            ("QUANTICK_CONTROL_MARK", "phase"),
            ("QUANTICK_CONTROL_ANNOTATE", "alpha"),
            ("QUANTICK_CONTROL_NOTIFY", "toast:beta"),
            ("QUANTICK_CONTROL_EVIDENCE", "all"),
        ],
    ),
];

#[test]
fn literal_recipient() {
    for &(case, env) in RECIPIENT_CASES {
        recipient_case(case, env);
    }
}

fn recipient_case(case: &str, env: Env) {
    eprintln!("control recipient case {case}");
    let recorded = RecordedEvents::default();
    let subscriber = tracing_subscriber::registry().with(recorded.clone());
    tracing::subscriber::with_default(subscriber, || recipient(case, env, &recorded));
}

fn recipient(case: &str, env: Env, recorded: &RecordedEvents) {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history_and_launch(8, captured_control_launch(env));
    match case {
        "F15-refusal" => {
            run_frame(&mut app, &ctx);
            assert_combined_actions(&app);
            assert_eq!(recorded.named("CONTROL_EVIDENCE_HOOK_REFUSED").len(), 1);
            assert!(recorded.named("CONTROL_EVIDENCE_CAPTURED").is_empty());
            assert!(
                app.control
                    .control_access
                    .as_ref()
                    .unwrap()
                    .is_disabled_for_test()
            );
        }
        "F05" => {
            let (mut empty, sender, _commands, _book) =
                test_app_with_launch(captured_control_launch(env));
            assert_eq!(empty.active_tab().drawing_pane().slots(), 0);
            run_frame(&mut empty, &ctx);
            assert_eq!(
                empty.control.scenarios.pending().annotation,
                Some(" alpha ")
            );
            assert!(
                empty
                    .active_tab()
                    .drawing_pane()
                    .drawings
                    .items()
                    .is_empty()
            );
            empty.active_tab_mut().flow_pane.spec.retain(TICK.of(1));
            empty.active_tab_mut().apply_spec_changes();
            empty.active_tab_mut().apply_spec_changes();
            sender
                .try_send(FeedEvent::Backfilled((1..=8).map(trade).collect()))
                .unwrap();
            run_frame(&mut empty, &ctx);
            assert!(empty.control.scenarios.pending().annotation.is_none());
            let drawings = empty.active_tab().drawing_pane().drawings.items();
            assert_eq!(drawings.len(), 1);
            assert_eq!(drawings[0].author.as_ref().unwrap().actor_kind, "agent");
            assert_eq!(
                drawings[0].tool.inline_text(drawings[0].payload.as_ref()),
                Some(" alpha ")
            );
            assert_eq!(drawings[0].points.len(), 1);
            assert_eq!(drawings[0].points[0].price, 100.8);
            assert_eq!(drawings[0].points[0].time_ms, Some(1800));
            assert_eq!(drawings[0].points[0].bar, 7.5);
            run_frame(&mut empty, &ctx);
            assert_eq!(empty.active_tab().drawing_pane().drawings.items().len(), 1);
        }
        "F06" => {
            assert!(app.control.scenarios.pending().annotation.is_none());
            run_frame(&mut app, &ctx);
            assert!(app.active_tab().drawing_pane().drawings.items().is_empty());
            assert!(app.control.scenarios.pending().annotation.is_none());
        }
        "F01" => {
            // What boot reads and enables: the flag, and the gateway slot the
            // constructor filled. A scratch directory keeps the test's
            // descriptor out of the machine's discovery directory.
            let launch = quantick_stores::launch_env::LaunchEnv::capture(fixed_env(env));
            let directory = crate::scratch::thread_dir("launch-access");
            let access = app.gateway_slot().as_mut().unwrap();
            assert!(access.launch_grant(launch.control_access));
            access.enable_for_test(crate::control::repaint(&ctx), directory, 4);
            assert!(!access.is_disabled_for_test());
        }
        "F03-empty" | "F03-padded" => {
            run_frame(&mut app, &ctx);
            let marks: Vec<_> = events(&app)
                .into_iter()
                .filter(|event| event["kind"] == "attention.mark.created")
                .collect();
            assert_eq!(marks.len(), 1);
            assert_eq!(marks[0]["actor"]["kind"], "human_ui");
            assert!(marks[0]["payload"]["target"]["pointer"].is_null());
            assert_eq!(
                marks[0]["payload"]["target"]["pointer_availability"],
                json!({"available": false, "reason": "pointer_is_not_over_a_painted_chart"})
            );
            assert_eq!(
                marks[0]["payload"]["note"],
                if case == "F03-empty" {
                    Value::Null
                } else {
                    json!(" 1 ")
                }
            );
            assert!(app.control.scenarios.pending().mark.is_none());
            run_frame(&mut app, &ctx);
            assert_eq!(
                events(&app)
                    .iter()
                    .filter(|event| event["kind"] == "attention.mark.created")
                    .count(),
                1
            );
        }
        "F07-toast" | "F07-popup" | "F07-sound" | "F07-invalid" => {
            run_frame(&mut app, &ctx);
            assert!(app.control.scenarios.pending().notification.is_none());
            let notifications: Vec<_> = events(&app)
                .into_iter()
                .filter(|event| event["module_id"] == "notify")
                .collect();
            if case == "F07-invalid" {
                assert!(notifications.is_empty());
                assert_eq!(recorded.named("CONTROL_NOTIFY_HOOK_REFUSED").len(), 1);
            } else {
                assert_eq!(notifications.len(), 1);
                let (channel, message) = match case {
                    "F07-toast" => ("toast", "message"),
                    "F07-popup" => ("popup", "hello:again"),
                    _ => ("sound", "beep"),
                };
                assert_eq!(notifications[0]["payload"]["channel"], channel);
                assert_eq!(notifications[0]["payload"]["message"], message);
                assert_eq!(notifications[0]["actor"]["kind"], "agent");
                if case == "F07-popup" {
                    let popup = app.surfaces.agent_popup.model_state.pending().unwrap();
                    assert_eq!(popup.title, "From your assistant");
                    assert_eq!(popup.message, "hello:again");
                    assert!(popup.author.contains("agent"));
                }
            }
            run_frame(&mut app, &ctx);
            assert_eq!(
                events(&app)
                    .iter()
                    .filter(|event| event["module_id"] == "notify")
                    .count(),
                notifications.len()
            );
        }
        "F08" | "F10" | "F11" | "F12" | "F13" | "F14" => {
            if case == "F08" {
                let access = app.control.control_access.take().unwrap();
                run_frame(&mut app, &ctx);
                assert_eq!(app.control.scenarios.pending().evidence, Some("all"));
                app.control.control_access = Some(access);
            }
            if matches!(case, "F11" | "F14") {
                for frame in 1..=120 {
                    let output = run_frame(&mut app, &ctx);
                    let viewport = output.viewport_output.get(&egui::ViewportId::ROOT).unwrap();
                    assert!(
                        viewport
                            .commands
                            .iter()
                            .any(|command| matches!(command, egui::ViewportCommand::Screenshot(_)))
                    );
                    assert_eq!(viewport.repaint_delay, std::time::Duration::ZERO);
                    assert_eq!(
                        app.control.scenarios.pending().evidence,
                        Some("all,screenshot"),
                        "wait frame {frame}"
                    );
                    assert_eq!(
                        app.control
                            .control_access
                            .as_ref()
                            .unwrap()
                            .retained_evidence_for_test(),
                        0
                    );
                }
            } else if matches!(case, "F12" | "F13") {
                run_frame(&mut app, &ctx);
                assert!(app.control.scenarios.pending().evidence.is_some());
                if case == "F12" {
                    let mut access = app.control.control_access.take().unwrap();
                    access.publish_screenshot_for_test(&mut app, test_screenshot(2, 2));
                    app.control.control_access = Some(access);
                } else {
                    let access = app.control.control_access.as_mut().unwrap();
                    assert!(access.is_disabled_for_test());
                    access
                        .configure_scopes(
                            "observe.system,observe.market,observe.events,observe.evidence",
                        )
                        .unwrap();
                }
            }
            run_frame(&mut app, &ctx);
            assert!(app.control.scenarios.pending().evidence.is_none());
            assert_eq!(
                app.control
                    .control_access
                    .as_ref()
                    .unwrap()
                    .retained_evidence_for_test(),
                1
            );
            let bundle = hook_bundle(&mut app, recorded);
            let expected_scopes: Vec<_> = app
                .control
                .control_access
                .as_ref()
                .unwrap()
                .readable_scopes()
                .into_iter()
                .map(|scope| scope.to_string())
                .collect();
            let actual_scopes: Vec<_> = bundle["snapshot"]["scopes"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect();
            assert_eq!(actual_scopes, expected_scopes);
            if matches!(case, "F10" | "F13") {
                assert_eq!(
                    recorded
                        .named("CONTROL_EVIDENCE_HOOK_SCREENSHOT_NOT_GRANTED")
                        .len(),
                    1
                );
                assert!(bundle["screenshot"].is_null());
                assert!(
                    bundle["coverage"]["not_captured"]
                        .to_string()
                        .contains("not_requested")
                );
                if case == "F10" {
                    assert_ne!(
                        app.surfaces.toast.model_state.message(),
                        Some("Your assistant captured a picture of this window.")
                    );
                    assert!(
                        !app.control
                            .control_access
                            .as_ref()
                            .unwrap()
                            .screenshot_armed_for_test()
                    );
                }
            }
            if matches!(case, "F11" | "F14") {
                assert_eq!(
                    recorded
                        .named("CONTROL_EVIDENCE_HOOK_GAVE_UP_ON_IMAGE")
                        .len(),
                    1
                );
                assert!(
                    bundle["coverage"]["not_captured"]
                        .to_string()
                        .contains("frame_not_delivered")
                );
                assert!(
                    !bundle["coverage"]["not_captured"]
                        .to_string()
                        .contains("not_requested")
                );
            }
            if case == "F12" {
                assert!(!bundle["screenshot"].is_null());
                assert_eq!(
                    app.surfaces.toast.model_state.message(),
                    Some("Your assistant captured a picture of this window.")
                );
            }
            if case == "F14" {
                app.control
                    .scenarios
                    .queue_evidence("all,screenshot".to_owned());
                run_frame(&mut app, &ctx);
                assert!(app.control.scenarios.pending().evidence.is_none());
                assert_eq!(
                    recorded
                        .named("CONTROL_EVIDENCE_HOOK_GAVE_UP_ON_IMAGE")
                        .len(),
                    2
                );
                assert_eq!(
                    app.control
                        .control_access
                        .as_ref()
                        .unwrap()
                        .retained_evidence_for_test(),
                    2
                );
            } else {
                run_frame(&mut app, &ctx);
                assert_eq!(
                    app.control
                        .control_access
                        .as_ref()
                        .unwrap()
                        .retained_evidence_for_test(),
                    1
                );
            }
        }
        other => panic!("unregistered recipient fixture {other}"),
    }
}

fn assert_combined_actions(app: &QuantickApp) {
    let items = app.active_tab().drawing_pane().drawings.items();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].tool.inline_text(items[0].payload.as_ref()),
        Some("alpha")
    );
    assert_eq!(items[0].author.as_ref().unwrap().actor_kind, "agent");
    let journal = events(app);
    let mark = journal
        .iter()
        .position(|event| event["kind"] == "attention.mark.created")
        .unwrap();
    let annotation = journal
        .iter()
        .position(|event| event["kind"] == "annotate.object.created")
        .unwrap();
    let notify = journal
        .iter()
        .position(|event| event["module_id"] == "notify")
        .unwrap();
    assert!(mark < annotation && annotation < notify);
    assert_eq!(journal[mark]["payload"]["note"], "phase");
    assert_eq!(journal[notify]["payload"]["message"], "beta");
}
