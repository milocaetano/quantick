//! The order in which a frame settles changed markets, deferred layouts and
//! indicator upkeep.
pub trait Host {
    /// Attach the selected market; report whether a live market changed.
    fn switch_market(&mut self) -> bool;
    fn apply_spec(&mut self);
    fn follow_market(&mut self);
    /// The open tabs, each of which may hold a deferred layout.
    fn open_tabs(&self) -> usize;
    /// Apply the deferred layout of the tab at screen position `index`.
    fn pending_layout(&mut self, index: usize);
    fn maintain_layouts(&mut self);
    fn maintain_workspaces(&mut self);
}

pub fn apply_feed_switch(host: &mut impl Host) {
    let changed = host.switch_market();
    host.apply_spec();
    if changed {
        host.follow_market();
    }
}

/// Every open tab settles its deferred layout, in screen order, before the
/// layouts and workspaces are maintained.
pub fn apply_layout_switches(host: &mut impl Host) {
    for index in 0..host.open_tabs() {
        host.pending_layout(index);
    }
    host.maintain_layouts();
    host.maintain_workspaces();
    host.follow_market();
}

/// What a frame's indicator upkeep touches, handed the view the layers draw into.
pub trait IndicatorUpkeep {
    type View: ?Sized;
    /// Reload every script whose source changed.
    fn reload_scripts(&mut self);
    /// Apply the indicator state a layout left pending.
    fn apply_pending_indicator_state(&mut self);
    fn maintain_layers(&mut self, view: &Self::View);
}

/// Changed scripts reload, then the pending indicator state, then the chart
/// layers that read both.
pub fn maintain_indicators<H: IndicatorUpkeep>(host: &mut H, view: &H::View) {
    host.reload_scripts();
    host.apply_pending_indicator_state();
    host.maintain_layers(view);
}

#[cfg(test)]
#[path = "frame_settlement_tests.rs"]
mod frame_settlement_tests;
