//! A plugin's panel over a workspace: a runaway screen stops alone, and what a
//! press loosens waits as any other change does.

use quantick_control::error::ControlError;
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::lock_script::register;
use quantick_control_handlers::trade::{Paper, PaperOwner, TradeDesk};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::command::Invoke;
use quantick_engine::civil::TzOffset;
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError,
};
use quantick_session::paper::SharedChange;
use serde_json::json;

use super::lock_calls_tests::{Access, Host};
use super::*;
use crate::hand_calls::{Hand, HandResult};
use crate::plugin_panel::load_tests::settle;
use crate::plugin_panel::{PanelHand, PluginPanel, draw, mark, may_read, press, shown};
use quantick_control_handlers::plugin_list::Folders;
use quantick_stores::plugins::PluginRegistry;

impl Hand for Host {
    fn invoke(&mut self, call: Invoke) -> HandResult {
        let answer = Self::invoke(self, call.id, &call.input);
        answer.map_err(|(refused, _)| ControlError::invalid_request(refused))
    }
}

/// No chart: the panel reads only the active desk.
struct NoChart;

impl PaperOwner for NoChart {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        None
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        None
    }
    fn persist(&mut self, _: SharedChange) {
        panic!("a panel persists nothing")
    }
    fn journal_scope(&self) -> JournalScope {
        panic!("a panel reads no journal")
    }
    fn journal_timezone(&self) -> TzOffset {
        panic!("a panel reads no journal")
    }
    fn edit_journal(&mut self, _: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        panic!("a panel edits no journal")
    }
}

impl Lend<Paper> for Host {
    fn lend(&mut self) -> Box<dyn PaperOwner + '_> {
        Box::new(NoChart)
    }
}

impl PanelHand for Host {
    fn plugin_panel(&mut self) -> &mut PluginPanel {
        &mut self.desk.runtime.plugin_panel
    }

    fn read(&mut self, call: &str) -> HandResult {
        let answer = Self::invoke(self, call, &json!({}));
        answer.map_err(|(refused, _)| ControlError::invalid_request(refused))
    }
}

/// Run `source` as the screen of the plugin `locks` and press it once.
fn pressed(host: &mut Host, source: &str) -> Option<String> {
    let files = vec![("screen.js".to_owned(), source.to_owned())];
    host.desk.runtime.plugin_panel.load("locks", files);
    press(host, "go", None);
    settle(host);
    host.desk.runtime.plugin_panel.said()
}

#[test]
fn a_runaway_screen_stops_alone_and_a_loosening_press_waits() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("plugin-panel");
    home.write(
        "library/few.js",
        r#"lock("Few", {}, () => {}); const few = input.int("Few", 1, { key: "few", min: 0, looser: "up" });"#,
    );
    let mut host = Host::open(&home);
    host.prints(1, 6);
    let few = json!({ "script": "few.js" });
    host.invoke("trade.lock.script.watch", &few)
        .expect("a lock");
    host.invoke(
        "trade.lock.script.count",
        &json!({ "row": "few.js", "counts": true }),
    )
    .expect("it counts");
    // The day has a trade, so what loosens waits.
    host.prints(7, 1);
    host.buy();
    host.prints(8, 1);

    let endless = "screen({ drawer() {}, press() { for (;;) {} } });";
    let said = pressed(&mut host, endless).expect("stopped");
    assert!(said.contains("time") || said.contains("fuel"), "{said}");

    // A press that answers no object does nothing.
    let bare = "screen({ drawer() {}, press() { return 5; } });";
    assert_eq!(pressed(&mut host, bare), None);

    let broken = vec![("screen.js".to_owned(), "for (;;) {}".to_owned())];
    host.desk.runtime.plugin_panel.load("broken", broken);
    settle(&mut host);
    let panel = &host.desk.runtime.plugin_panel;
    assert!(panel.said().is_some());

    let loosen = r#"screen({ drawer() { return { shapes: [] }; }, press() {
        return { memo: { sent: true }, do: { call: "trade.lock.script.inputs.set",
            input: { row: "few.js", values: { few: { type: "int", value: 5 } } } } };
    } });"#;
    assert_eq!(pressed(&mut host, loosen), None, "another screen runs on");
    let memo = host.desk.runtime.plugin_panel.memo();
    assert_eq!(memo, json!({ "sent": true }), "taken: its call went out");
    let read = host
        .invoke("trade.lock.script.answers", &json!({}))
        .expect("reads");
    assert_eq!(read["locks"][0]["waits_until_next_session"], true);
    assert_eq!(read["locks"][0]["inputs_in_force"][0]["value"]["value"], 1);
}

#[test]
fn a_read_of_the_folders_that_does_not_answer_keeps_the_last_strip() {
    let home = ScratchDir::new("plugin-panel-busy-disk");
    home.write(
        "plugins/range/plugin.toml",
        "schema = 1\nid = \"range\"\nname = \"Range\"\nshort_name = \"Range\"\nchip = \"R\"\n\
         version = \"0.1.0\"\ndescription = \"Range.\"\ncapabilities = [\"scripts\"]\n\
         screen = [\"screen.js\"]\n",
    );
    let mut host = Host::open(&home);
    let (answered, asked) = std::sync::mpsc::channel();
    let found = Folders {
        plugins: PluginRegistry::discover(&home.path().join("plugins")),
        ..Folders::read(None)
    };
    assert!(answered.send(found).is_ok());
    host.desk.runtime.plugin_panel.shelf.asked = Some(asked);
    let strip = shown(&mut host, false, false).expect("a panel").buttons;
    assert_eq!(strip[0].id, "range");

    // Held and never sent: a disk that does not answer.
    let (_busy, asked) = std::sync::mpsc::channel();
    host.desk.runtime.plugin_panel.shelf.asked = Some(asked);
    let kept = shown(&mut host, false, false)
        .expect("the panel stays")
        .buttons;
    assert!(kept == strip);
}

#[test]
fn a_panel_looks_only_through_calls_that_change_nothing() {
    let mut registry: ActionRegistry<Host, Access> = ActionRegistry::new();
    register(&mut registry).expect("docks");
    let read: Vec<_> = (registry.descriptors().filter(|call| may_read(call)))
        .map(|call| call.id.as_str().to_owned())
        .collect();
    assert_eq!(read, ["trade.lock.script.answers"]);
}

#[test]
fn a_faulted_lamp_stays_and_says_so() {
    let home = ScratchDir::new("plugin-lamp");
    let mut host = Host::open(&home);
    let load = |host: &mut Host, id: &str, source: &str| {
        let files = vec![("screen.js".to_owned(), source.to_owned())];
        host.desk.runtime.plugin_panel.load(id, files);
        settle(host);
    };
    let lit = |host: &mut Host| {
        let lamps = host.desk.runtime.plugin_panel.lamps("", "");
        let lamp = lamps.first().expect("a lamp");
        (lamp.word.clone(), lamp.figures.clone())
    };
    let stopped = |name: &str| (name.to_owned(), "stopped".to_owned());

    let runaway = r#"screen({ drawer() { for (;;) {} }, lamp() { return { word: "WIN" }; } });"#;
    load(&mut host, "locks", runaway);
    mark(&mut host);
    settle(&mut host);
    assert_eq!(lit(&mut host), ("WIN".to_owned(), String::new()));
    draw(&mut host);
    settle(&mut host);
    assert_eq!(lit(&mut host), stopped("locks"));
    // Files that no longer load keep the lamp they had.
    load(&mut host, "locks", "screen({");
    assert_eq!(lit(&mut host), stopped("locks"));
    // Never ran: its text says it meant to light one.
    load(&mut host, "broken", "screen({ lamp( ");
    assert_eq!(lit(&mut host), stopped("broken"));
}

#[path = "plugin_panel_frame_tests.rs"]
mod frame_tests;
