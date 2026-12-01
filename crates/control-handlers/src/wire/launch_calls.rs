//! A scripted launch's values read as the named calls they stand for: each
//! returns the registered capability and its input, or nothing for a value it
//! cannot read, so a typo in a validation script changes nothing.

use quantick_control::wire::{CanonicalDecimal, WireU64};
use quantick_layers::ChartLayer;
use quantick_workspace::orderflow_panel::PanelSection;
use serde_json::{Value, json};

use crate::orderflow_settings;
use crate::wire::{layers, layout, price_axis};

/// A registered capability and the input a launch runs it with.
pub type LaunchCall = (&'static str, Value);

/// A reader for a value that sets one pane.
pub type PaneCall = fn(&str, u64, u64) -> Option<LaunchCall>;

/// `low:high`: hold that price range on the pane.
#[must_use]
pub fn price_range(value: &str, tab_id: u64, pane_id: u64) -> Option<LaunchCall> {
    let (low, high) = value.split_once(':')?;
    let mode = price_axis::PriceAxisMode::Manual {
        low: CanonicalDecimal::new(low.trim()).ok()?,
        high: CanonicalDecimal::new(high.trim()).ok()?,
    };
    mode.range().ok()??;
    let (tab_id, pane_id) = (WireU64::new(tab_id), WireU64::new(pane_id));
    let input = price_axis::PriceAxisInput {
        tab_id,
        pane_id,
        mode,
    };
    Some((
        price_axis::PRICE_AXIS_CAPABILITY_ID,
        serde_json::to_value(input).ok()?,
    ))
}

/// `on` or `off`: the Tape switch on the pane's header.
#[must_use]
pub fn tape(value: &str, tab_id: u64, pane_id: u64) -> Option<LaunchCall> {
    let visible = match value.trim() {
        "on" => true,
        "off" => false,
        _ => return None,
    };
    layer(ChartLayer::TapeChart, visible, tab_id, pane_id)
}

/// One layer switch on one pane, as its menu row moves it.
#[must_use]
pub fn layer(layer: ChartLayer, visible: bool, tab_id: u64, pane_id: u64) -> Option<LaunchCall> {
    let input = layers::SetVisibilityInput {
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
        layer_id: layer.id().to_owned(),
        visible,
    };
    Some((
        layers::SET_VISIBILITY_CAPABILITY_ID,
        serde_json::to_value(input).ok()?,
    ))
}

/// The order-flow panel opened on `section`, as the window menu opens it.
#[must_use]
pub fn orderflow_panel(tab_id: u64, section: PanelSection) -> Option<LaunchCall> {
    let input = orderflow_settings::SettingsOpenInput {
        tab_id: WireU64::new(tab_id),
        section: Some(section.into()),
    };
    Some((
        orderflow_settings::OPEN_CAPABILITY_ID,
        serde_json::to_value(input).ok()?,
    ))
}

/// A layout by name: switch to it, or create it when the book has none.
#[must_use]
pub fn layout_tab(name: &str, known: bool) -> LaunchCall {
    let id = if known {
        layout::TAB_SWITCH_CAPABILITY_ID
    } else {
        layout::TAB_CREATE_CAPABILITY_ID
    };
    (id, json!({ "name": name }))
}

/// A `1` switch for a call that takes no input of its own; anything else is
/// no call.
#[must_use]
pub fn when_one(value: Option<&str>, capability: &'static str) -> Option<LaunchCall> {
    crate::wire::launch_values::one(value).then(|| (capability, json!({})))
}

/// `session:<key>` or `day:<YYYY-MM-DD>:<key>`; admission validates the named session.
pub fn session_report(value: &str) -> Option<LaunchCall> {
    let (kind, rest) = value.split_once(':')?;
    let input = match kind {
        "session" if !rest.is_empty() => crate::wire::session_reports::ReportInput::Session {
            session: rest.to_owned(),
        },
        "day" => {
            let (day, session) = rest.split_once(':')?;
            crate::wire::session_reports::ReportInput::Day {
                day: day.to_owned(),
                session: session.to_owned(),
            }
        }
        _ => return None,
    };
    Some((
        crate::wire::session_reports::REPORT_OPEN_CAPABILITY_ID,
        serde_json::to_value(input).ok()?,
    ))
}

#[cfg(test)]
#[path = "launch_calls_tests.rs"]
mod tests;
