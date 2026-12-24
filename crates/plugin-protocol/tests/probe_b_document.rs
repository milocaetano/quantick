//! Black-box probe: every example of the document, read from the document itself.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_plugin_protocol::{ExecutionQuote, HostToPluginMsg, PluginExecution, PluginToHostMsg};
use serde_json::Value;

const DOCUMENT: &str = include_str!("../../../docs/plugins/PROTOCOL.md");

fn examples() -> Vec<String> {
    let mut lines = Vec::new();
    let mut inside = false;
    for line in DOCUMENT.lines().map(str::trim) {
        if line.starts_with("```") {
            inside = line == "```json";
        } else if inside && !line.is_empty() {
            lines.push(line.to_owned());
        }
    }
    lines
}

fn kind(line: &str) -> String {
    let value: Value = serde_json::from_str(line).unwrap();
    value["type"].as_str().unwrap().to_owned()
}

#[test]
fn probe_every_documented_example_parses_validates_and_round_trips() {
    let lines = examples();
    let mut execution: Option<PluginExecution> = None;
    let mut seen = Vec::new();
    for line in &lines {
        let to_plugin = serde_json::from_str::<HostToPluginMsg>(line);
        let to_core = serde_json::from_str::<PluginToHostMsg>(line);
        assert_ne!(to_plugin.is_ok(), to_core.is_ok(), "one direction: {line}");
        let original: Value = serde_json::from_str(line).unwrap();
        if let Ok(msg) = to_plugin {
            let declared = execution.as_ref().expect("hello comes first");
            msg.validate(declared)
                .unwrap_or_else(|error| panic!("{line}: {error}"));
            assert_eq!(serde_json::to_value(&msg).unwrap(), original, "{line}");
        }
        if let Ok(msg) = to_core {
            match &msg {
                PluginToHostMsg::Hello {
                    execution: Some(declared),
                    ..
                } => {
                    declared.validate().unwrap();
                    execution = Some(declared.clone());
                }
                PluginToHostMsg::OrderReport(report) => report.validate().unwrap(),
                PluginToHostMsg::ExecSnapshot { orders, .. } => {
                    for report in orders {
                        report.validate().unwrap();
                    }
                }
                PluginToHostMsg::QuoteReference { last, .. } => {
                    let quote: ExecutionQuote = serde_json::from_str(line).unwrap();
                    assert_eq!(quote.last, *last);
                    assert!(last.is_some());
                }
                _ => {}
            }
            let again: PluginToHostMsg =
                serde_json::from_str(&serde_json::to_string(&msg).unwrap()).unwrap();
            assert_eq!(again, msg, "{line}");
            // Every field written in the document is one the type knows.
            let written = serde_json::to_value(&msg).unwrap();
            for (field, value) in original.as_object().unwrap() {
                assert_eq!(&written[field], value, "{field} in {line}");
            }
        }
        seen.push(kind(line));
    }
    assert_eq!(lines.len(), 25, "examples read from the document");
    for expected in [
        "hello",
        "exec_link",
        "exec_account",
        "exec_status",
        "exec_watch",
        "quote_reference",
        "order_place",
        "order_report",
        "order_cancel",
        "request_result",
        "position_report",
        "protect_place",
        "order_amend",
        "exec_snapshot_request",
        "exec_snapshot",
        "flatten",
        "shutdown",
    ] {
        assert!(seen.iter().any(|kind| kind == expected), "no {expected}");
    }
}
