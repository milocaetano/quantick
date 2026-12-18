//! The conversation over a focused chart on the test tab shell: what it
//! captures, previews, warms and saves, with the provider at a fixture endpoint.
use super::http::{endpoint, settings};
use super::*;
use quantick_chart::state::BarSpec;
use quantick_session::tab::Tab;
use quantick_session::tab::test_support::{FakePort, TestShell, TestTab, trade};
use quantick_session::tab_core::Now;
use quantick_ui_model::strategy_describe::{Command, Intent, Phase, State, Status, conversation};
use quantick_workspace::arrangement::{Arrangement, TabId};
use quantick_workspace::lifetime::WorkspaceId;
use rust_decimal::Decimal;
use serde_json::{Value, json};

type Tabs = Arrangement<TestTab>;

const SENTENCE: &str = "On this Renko chart, alert at brick close when the brick reverses color and its point of control moves in the same direction. For an up brick after a down brick, the POC must be higher. For a down brick after an up brick, the POC must be lower.";
const ORACLE: &str = include_str!("../../../ui-egui/scripts/renko_poc_flip.pine");

/// One window holding one `binance`/`TESTUSDT` tab on 50-tick bars.
fn tabs() -> Tabs {
    let now = Now {
        at: std::time::Instant::now(),
        wall_ms: 0,
    };
    let dir = crate::scratch::thread_dir("strategy-describe-tab");
    let (feed, symbol, port) = ("binance".into(), "TESTUSDT".into(), FakePort::default());
    let tab = Tab::new(0, feed, symbol, BarSpec::Tick(50), port, dir, now);
    Arrangement::new(WorkspaceId(1), TabId(0), tab)
}

fn focused_tab(tabs: &mut Tabs) -> &mut TestTab {
    tabs.by_id_mut(0).unwrap()
}

/// A worker posting to `endpoint` with the literal key `fixture-credential`.
fn worker(endpoint: &str) -> Worker {
    Worker::configured(settings(endpoint, "key='fixture-credential'"), |_| None).unwrap()
}

/// One conversation over `tabs`' focused chart, saving into `library`.
struct Session<'a> {
    state: State,
    worker: Worker,
    tabs: &'a mut Tabs,
    library: &'a std::path::Path,
}

impl Session<'_> {
    /// One intent through the conversation; a refusal comes back as it prints.
    fn dispatch(&mut self, intent: Intent) -> Result<Status, String> {
        let mut chart = Focused::<TestShell>::new(self.tabs, Some(self.library));
        conversation::dispatch(&mut self.state, &mut self.worker, &mut chart, intent)
            .map_err(|refused| format!("{refused:?}"))
    }
    fn command(&mut self, command: Command) -> Status {
        self.dispatch(Intent::Command(command)).unwrap()
    }
    /// Run presented frames until the conversation reaches `phase`.
    fn wait(&mut self, phase: Phase) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while self.state.status.phase != phase {
            assert!(
                self.state.status.phase != Phase::Failed && std::time::Instant::now() < deadline,
                "waiting for {phase:?}: {:?}",
                self.state.status
            );
            std::thread::sleep(Duration::from_millis(5));
            let mut chart = Focused::<TestShell>::new(self.tabs, Some(self.library));
            conversation::frame(&mut self.state, &mut self.worker, &mut chart, None, None).unwrap();
        }
    }
    fn submit(&mut self, text: &str) {
        let revision = self.state.status.revision;
        let text = text.into();
        self.command(Command::Submit { revision, text });
    }
}

/// A chart naming the credential is refused at capture, and the open
/// conversation is left as it was.
#[test]
fn a_chart_naming_the_credential_is_refused_at_capture() {
    let mut tabs = tabs();
    let library = crate::scratch::ScratchDir::new("describe-capture");
    let mut session = Session {
        state: State::default(),
        worker: worker("http://127.0.0.1:9/v1/chat/completions"),
        tabs: &mut tabs,
        library: &library,
    };
    let clean = session.command(Command::Open);
    let core = &mut focused_tab(session.tabs).core;
    let original = std::mem::replace(&mut core.active.1, "fixture-credential".into());
    let refused = session
        .dispatch(Intent::Command(Command::Open))
        .unwrap_err();
    assert!(!refused.contains("fixture-credential"));
    assert_eq!(session.state.status, clean);
    focused_tab(session.tabs).core.active.1 = original;
    assert_eq!(session.command(Command::Read), clean);
}

/// Seventy alternating prints and a run of heavy reversals: four closed
/// three-tick Renko bricks with footprints, and one still forming.
fn seed_renko(tab: &mut TestTab) {
    let pane = &mut tab.flow_pane;
    pane.set_spec(
        quantick_engine::bar_registry::BUILTIN_BARS
            .parse("renko:3")
            .unwrap(),
    );
    pane.series.state.set_footprint_group(Decimal::ONE);
    pane.series.state.set_footprint_enabled(true);
    let mut levels: Vec<(i64, i64)> = (0..70).map(|i| (100 + i % 2, 1)).collect();
    levels.extend([
        (99, 1),
        (102, 1000),
        (105, 1),
        (106, 1000),
        (107, 1),
        (103, 1000),
        (101, 1),
    ]);
    for (i, (price, quantity)) in levels.into_iter().enumerate() {
        let mut print = trade(i as u64 + 1);
        print.price = price.into();
        print.quantity = quantity.into();
        pane.ingest_live_trade(&print);
    }
    assert_eq!(pane.closed_slots(), 4);
    assert!(pane.series.state.partial().is_some());
}

/// A question, a draft that fails to compile and its repair: the preview
/// marks the confirmed reversals, a later print does not move it, and the
/// save writes the source once and arms it on the chart.
#[test]
fn renko_poc_flip_chat_to_alarm() {
    let (endpoint, server) = endpoint(vec![
        json!({"question":"Both directions?"}),
        json!({"source":"indicator(\"incomplete\")\nx = missing_variable","summary":"Draft"}),
        json!({"source":ORACLE,"summary":"Ring on a POC-confirmed brick reversal."}),
    ]);
    let mut tabs = tabs();
    seed_renko(focused_tab(&mut tabs));
    let library = crate::scratch::ScratchDir::new("describe-renko");
    let mut session = Session {
        state: State::default(),
        worker: worker(&endpoint),
        tabs: &mut tabs,
        library: &library,
    };
    session.command(Command::Open);
    session.submit(SENTENCE);
    session.wait(Phase::Question);
    session.submit("Yes, both.");
    session.wait(Phase::Preview);
    assert_eq!(session.state.context().unwrap().history.len(), 4);
    let status = session.state.status.clone();
    let markers = &status.draft.as_ref().unwrap().markers;
    assert_eq!(
        markers.iter().map(|m| (m.slot, m.side)).collect::<Vec<_>>(),
        [
            (1, quantick_engine::Side::Buy),
            (3, quantick_engine::Side::Sell)
        ]
    );
    let mut tail = trade(100);
    tail.price = Decimal::from(97);
    let pane = &mut focused_tab(session.tabs).flow_pane;
    pane.ingest_live_trade(&tail);
    assert!(pane.closed_slots() > 4);
    assert_eq!(session.command(Command::Read), status);
    let cmd = Command::Save {
        revision: status.revision,
        id: "confirmed.pine".into(),
    };
    let saved = session.command(cmd.clone());
    assert_eq!(saved.phase, Phase::Saved, "{saved:?}");
    assert_eq!(session.command(cmd), saved);
    let alarms = focused_tab(session.tabs)
        .core
        .market
        .strategies
        .script_readings();
    assert_eq!(alarms.len(), 2);
    assert!(
        alarms
            .iter()
            .all(|a| a.script == "confirmed.pine" && a.disarm_reason.is_none())
    );
    assert_eq!(
        std::fs::read_to_string(library.join("confirmed.pine")).unwrap(),
        ORACLE
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    for request in &requests {
        assert!(request.to_string().contains(SENTENCE));
        assert_eq!(request["messages"][1], requests[0]["messages"][1]);
    }
    let correction = requests[2]["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(
        correction.contains("PINE_")
            && correction.contains("line")
            && correction.contains("missing_variable")
    );
}

/// A save the library refuses, by a name already taken or a library that
/// is a file, arms nothing and never retries the write.
#[test]
fn save_failure_does_not_register_alarms_or_retry_a_file_write() {
    for collision in [true, false] {
        let reply: Value = json!({"source":ORACLE,"summary":"Confirmed reversal"});
        let (endpoint, server) = endpoint(vec![reply]);
        let dir = crate::scratch::ScratchDir::new("describe-failed-save");
        let file = dir.write("occupied.pine", "original source");
        let mut tabs = tabs();
        let mut session = Session {
            state: State::default(),
            worker: worker(&endpoint),
            tabs: &mut tabs,
            library: if collision { dir.path() } else { &file },
        };
        session.command(Command::Open);
        session.submit("Ring on reversal");
        session.wait(Phase::Preview);
        let cmd = Command::Save {
            revision: session.state.status.revision,
            id: "occupied.pine".into(),
        };
        let result = session.command(cmd.clone());
        assert_eq!(result.phase, Phase::Failed);
        assert!(!result.message.is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "original source");
        std::fs::remove_file(&file).unwrap();
        assert_eq!(session.command(cmd), result);
        let strategies = &focused_tab(session.tabs).core.market.strategies;
        assert!(strategies.script_readings().is_empty());
        server.join().unwrap();
    }
}
