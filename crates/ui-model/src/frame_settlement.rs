//! The order in which a frame settles changed markets and deferred layouts.
pub trait Host {
    /// Attach the selected market; report whether a live market changed.
    fn switch_market(&mut self) -> bool;
    fn apply_spec(&mut self);
    fn follow_market(&mut self);
    /// The open tabs, each of which may hold a deferred layout.
    fn tab_count(&self) -> usize;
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
    for index in 0..host.tab_count() {
        host.pending_layout(index);
    }
    host.maintain_layouts();
    host.maintain_workspaces();
    host.follow_market();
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
        fn tab_count(&self) -> usize {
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
}
