//! A plugin's panel over a workspace: a runaway screen stops alone, and what a
//! press loosens waits as any other change does.

use quantick_control::error::ControlError;
use quantick_control_handlers::lend::Lend;
use quantick_control_wire::command::Invoke;
use serde_json::json;

use super::lock_calls_tests::Host;
use super::*;
use crate::hand_calls::{Hand, HandResult};
use crate::plugin_panel::{PanelDesk, Panels, press, shown};

impl Hand for Host {
    fn invoke(&mut self, call: Invoke) -> HandResult {
        let answer = Self::invoke(self, call.id, &call.input);
        answer.map_err(|(refused, _)| ControlError::invalid_request(refused))
    }
}

impl Lend<Panels> for Host {
    fn lend(&mut self) -> PanelDesk<'_> {
        PanelDesk {
            panel: &mut self.desk.runtime.plugin_panel,
            asset: "SIM".to_owned(),
            assets: Vec::new(),
            library: None,
        }
    }
}

/// Run `source` as the screen of the plugin `locks` and press it once.
fn pressed(host: &mut Host, source: &str) -> Option<String> {
    let files = vec![("screen.js".to_owned(), source.to_owned())];
    host.desk.runtime.plugin_panel.load("locks", files);
    press(host, "go", None);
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
    let few = json!({ "script": "few.js" });
    host.invoke("trade.lock.script.watch", &few)
        .expect("a lock");
    host.invoke(
        "trade.lock.script.count",
        &json!({ "row": "few.js", "counts": true }),
    )
    .expect("it counts");

    let endless = "screen({ drawer() {}, press() { for (;;) {} } });";
    let said = pressed(&mut host, endless).expect("stopped");
    assert!(said.contains("time") || said.contains("fuel"), "{said}");

    let loosen = r#"screen({ drawer() { return { shapes: [] }; }, press() {
        return { do: { call: "trade.lock.script.inputs.set",
            input: { row: "few.js", values: { few: { type: "int", value: 5 } } } } };
    } });"#;
    assert_eq!(pressed(&mut host, loosen), None, "another screen runs on");
    let read = host
        .invoke("trade.lock.script.answers", &json!({}))
        .expect("reads");
    assert_eq!(read["locks"][0]["waits_until_next_session"], true);
    assert_eq!(read["locks"][0]["inputs_in_force"][0]["value"]["value"], 1);
    let _ = shown(&mut host, false);
}
