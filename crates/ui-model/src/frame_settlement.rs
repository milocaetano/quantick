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
mod tests {
    use super::*;
    #[derive(Default)]
    struct FakeHost {
        changed: bool,
        tabs: usize,
        calls: Vec<String>,
    }
    impl Host for FakeHost {
        fn switch_market(&mut self) -> bool {
            self.calls.push("switch".into());
            self.changed
        }
        fn apply_spec(&mut self) {
            self.calls.push("spec".into());
        }
        fn follow_market(&mut self) {
            self.calls.push("follow".into());
        }
        fn open_tabs(&self) -> usize {
            self.tabs
        }
        fn pending_layout(&mut self, index: usize) {
            self.calls.push(format!("pending {index}"));
        }
        fn maintain_layouts(&mut self) {
            self.calls.push("layouts".into());
        }
        fn maintain_workspaces(&mut self) {
            self.calls.push("workspaces".into());
        }
    }
    impl IndicatorUpkeep for FakeHost {
        type View = ();
        fn reload_scripts(&mut self) {
            self.calls.push("scripts".into());
        }
        fn apply_pending_indicator_state(&mut self) {
            self.calls.push("indicator state".into());
        }
        fn maintain_layers(&mut self, (): &()) {
            self.calls.push("layers".into());
        }
    }
    #[test]
    fn only_a_changed_market_moves_layouts_after_its_spec() {
        let mut host = FakeHost::default();
        apply_feed_switch(&mut host);
        assert_eq!(host.calls, ["switch", "spec"]);
        host.calls.clear();
        host.changed = true;
        apply_feed_switch(&mut host);
        assert_eq!(host.calls, ["switch", "spec", "follow"]);
    }
    #[test]
    fn seeded_workspace_ownership_is_settled_before_chart_input() {
        let mut host = FakeHost {
            tabs: 2,
            ..FakeHost::default()
        };
        apply_layout_switches(&mut host);
        let order = ["pending 0", "pending 1", "layouts", "workspaces", "follow"];
        assert_eq!(host.calls, order);
    }
    #[test]
    fn layers_are_maintained_after_the_scripts_and_indicator_state_they_read() {
        let mut host = FakeHost::default();
        maintain_indicators(&mut host, &());
        assert_eq!(host.calls, ["scripts", "indicator state", "layers"]);
    }
}
