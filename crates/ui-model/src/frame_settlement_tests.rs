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
