//! The pictures of the tabs nobody looks at: one tab at a time is asked to
//! have its own ready ([`PaneCore::prepare_hidden`]), so a switch shows it on
//! its first frame. Never while the trader's hand works on the chart.
//!
//! [`PaneCore::prepare_hidden`]: quantick_session::pane_core::PaneCore::prepare_hidden

use quantick_chart_interaction::pane::PaneSide;
use quantick_session::pane_stack::TabPane;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_workspace::arrangement::Arrangement;

/// The time between two tabs asked.
const GAP_MS: i64 = 1_000;

/// Whose turn it is.
#[derive(Debug, Default)]
pub struct HiddenTabs {
    turn: usize,
    asked_ms: i64,
}

impl HiddenTabs {
    /// Ask the next hidden tab, once the last was asked long enough before
    /// `now_ms`.
    pub fn prepare<S: TabShell>(&mut self, tabs: &mut Arrangement<Tab<S>>, now_ms: i64) {
        if (now_ms - self.asked_ms).abs() < GAP_MS {
            return;
        }
        self.asked_ms = now_ms;
        let active = tabs.active_id();
        let Some(shown) = (tabs.iter_with_ids_mut()).find_map(|(id, tab)| {
            let busy = tab.panes_mut().any(|pane| pane.hand_busy());
            let chart = tab.flow_pane.drawn_chart();
            (id == active && !busy).then_some(chart?.area)
        }) else {
            return;
        };
        let hidden = tabs.iter_mut().len().saturating_sub(1);
        let turn = self.turn.checked_rem(hidden).unwrap_or(0);
        self.turn = turn + 1;
        let next = (tabs.iter_with_ids_mut())
            .filter(|(id, _)| *id != active)
            .nth(turn);
        if let Some((_, tab)) = next
            && tab.drawn_panes().shows(PaneSide::Flow)
        {
            let pane = &mut tab.flow_pane;
            let area = pane.drawn_chart().map_or(shown, |chart| chart.area);
            let auto_range = pane.auto_range();
            pane.prepare_hidden((area.width(), area.height()), auto_range);
        }
    }
}

#[cfg(test)]
#[path = "hidden_tabs_tests.rs"]
mod tests;
