//! The application's side of the shared DTO vocabulary: finite-float
//! conversion to wire decimals, and the one walk every projection takes over
//! a tab's panes.

use crate::{
    pane::{ChartPane, PaneSide},
    shell::Tab,
};

/// A reading that is finite by construction (a viewport scale, an egui pointer
/// coordinate), on the wire as a decimal.
#[allow(
    clippy::expect_used,
    reason = "callers pass values that are finite by construction"
)]
pub(crate) fn finite_f32(
    value: f32,
    decimal_places: u32,
) -> quantick_control::wire::CanonicalDecimal {
    quantick_control::wire::canonical_f32(value, decimal_places)
        .expect("a finite value has a decimal form")
}

/// The panes the active layout actually shows, in the order they are drawn.
///
/// One rule for every projection that walks a tab's canvases: a pane the
/// cursor can resolve against is a pane the scene lists, because both ask
/// here, and both ask `Tab::drawn_panes`, which the focus asks too.
pub(crate) fn visible_panes(tab: &Tab) -> Vec<(&ChartPane, PaneSide)> {
    let drawn = tab.drawn_panes();
    let time = (tab.time_panes.iter().enumerate()).map(|(slot, time)| (time, PaneSide::Time(slot)));
    let flow = std::iter::once((&tab.flow_pane, PaneSide::Flow));
    time.chain(flow)
        .filter(|(_, side)| drawn.shows(*side))
        .collect()
}
