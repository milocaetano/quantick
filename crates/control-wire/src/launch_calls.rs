//! A scripted launch's values read as the named calls they stand for: each
//! returns the calls to run, or none for a value it cannot read, so a typo in
//! a validation script changes nothing.

use quantick_control::wire::WireU64;
use quantick_control_host::authority::CAPABILITY_VERSION;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::command::Invoke;
use crate::{session_reports, workspace};

/// One entry of a `QUANTICK_CALLS` list.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listed {
    id: String,
    #[serde(default = "published")]
    version: u32,
    #[serde(default = "no_input")]
    input: Value,
}

const fn published() -> u32 {
    CAPABILITY_VERSION
}

fn no_input() -> Value {
    json!({})
}

/// The calls a JSON `list` names, in order: `id`, and `version` and `input`
/// where the call needs them. An unquoted `{tab_id}` or `{pane_id}` is the
/// active tab or its flow pane, the names `crate::readback`'s samples use.
///
/// # Errors
/// The list is not JSON of that shape once filled.
pub fn listed(list: &str, (tab_id, pane_id): (u64, u64)) -> Result<Vec<Invoke>, serde_json::Error> {
    let id = |id: u64| json!(WireU64::new(id)).to_string();
    let list = list
        .replace("{tab_id}", &id(tab_id))
        .replace("{pane_id}", &id(pane_id));
    let calls: Vec<Listed> = serde_json::from_str(&list)?;
    let invoke = |call: Listed| Invoke {
        // Read once a launch, so the few bytes it keeps are bounded.
        id: call.id.leak(),
        version: call.version,
        input: call.input,
    };
    Ok(calls.into_iter().map(invoke).collect())
}

/// A layout by name: switch to it, or create it when the book has none.
#[must_use]
pub fn layout_tab(name: &str, known: bool) -> Invoke {
    if known {
        let input = workspace::SwitchLayoutTabInput {
            layout: workspace::LayoutTabTarget {
                layout_id: None,
                name: Some(name.to_owned()),
            },
            ..Default::default()
        };
        return Invoke::new(workspace::TAB_SWITCH_COMMAND, &input);
    }
    Invoke {
        id: workspace::TAB_CREATE_CAPABILITY_ID,
        version: CAPABILITY_VERSION,
        input: json!({ "name": name }),
    }
}

/// `session:<key>` or `day:<YYYY-MM-DD>:<key>`; admission validates the named session.
pub fn session_report(value: &str) -> Option<Invoke> {
    let (kind, rest) = value.split_once(':')?;
    let input = match kind {
        "session" if !rest.is_empty() => session_reports::ReportInput::Session {
            session: rest.to_owned(),
        },
        "day" => {
            let (day, session) = rest.split_once(':')?;
            session_reports::ReportInput::Day {
                day: day.to_owned(),
                session: session.to_owned(),
            }
        }
        _ => return None,
    };
    Some(Invoke::new(session_reports::REPORT_OPEN_COMMAND, &input))
}

#[cfg(test)]
#[path = "launch_calls_tests.rs"]
mod tests;
