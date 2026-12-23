//! A scripted launch's values read as the named calls they stand for: each
//! returns the call to run, or nothing for a value it cannot read, so a typo in
//! a validation script changes nothing.

use quantick_control::wire::{CanonicalDecimal, WireU64};
use quantick_control_host::authority::CAPABILITY_VERSION;
use quantick_layers::ChartLayer;
use serde_json::json;

use crate::command::Invoke;
use crate::{layers, price_axis, session_reports, workspace};

/// A reader for a value that sets one pane.
pub type PaneCall = fn(&str, u64, u64) -> Option<Invoke>;

/// `low:high`: hold that price range on the pane.
#[must_use]
pub fn price_range(value: &str, tab_id: u64, pane_id: u64) -> Option<Invoke> {
    let (low, high) = value.split_once(':')?;
    let mode = price_axis::PriceAxisMode::Manual {
        low: CanonicalDecimal::new(low.trim()).ok()?,
        high: CanonicalDecimal::new(high.trim()).ok()?,
    };
    mode.range().ok()??;
    let input = price_axis::PriceAxisInput {
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
        mode,
    };
    Some(Invoke::new(price_axis::PRICE_AXIS_COMMAND, &input))
}

/// `on` or `off`: the Tape switch on the pane's header.
#[must_use]
pub fn tape(value: &str, tab_id: u64, pane_id: u64) -> Option<Invoke> {
    let visible = match value.trim() {
        "on" => true,
        "off" => false,
        _ => return None,
    };
    Some(layer(ChartLayer::TapeChart, visible, tab_id, pane_id))
}

/// One layer switch on one pane, as its menu row moves it.
#[must_use]
pub fn layer(layer: ChartLayer, visible: bool, tab_id: u64, pane_id: u64) -> Invoke {
    let input = layers::SetVisibilityInput {
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
        layer_id: layer.id().to_owned(),
        visible,
    };
    Invoke::new(layers::SET_VISIBILITY_COMMAND, &input)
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

/// A `1` switch for a call that takes no input of its own; anything else is
/// no call.
#[must_use]
pub fn when_one(value: Option<&str>, id: &'static str) -> Option<Invoke> {
    crate::launch_values::one(value).then(|| Invoke {
        id,
        version: CAPABILITY_VERSION,
        input: json!({}),
    })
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
