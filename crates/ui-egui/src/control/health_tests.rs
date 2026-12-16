use crate::app::{TabsPort, control_host::tests::fake::FakeWindow};
use quantick_control_handlers::health::HealthTab;

#[test]
fn a_fresh_tab_lends_its_panes_and_no_tape_or_anomaly() {
    let window = FakeWindow::new();
    let reads = window.tab_reads();
    let (_, tab) = reads.tabs().iter_with_ids().next().expect("one tab");
    assert_eq!(tab.feed_integrity().anomalies.get(), 0);
    assert_eq!(
        (tab.arrival_latency_ms(), tab.latency_split()),
        (None, None)
    );
    let mut panes = Vec::new();
    tab.visit_panes(&mut |all| panes.extend(all.map(|pane| pane.pane_id)));
    let ids: Vec<u64> = tab.panes().map(|(pane, _)| pane.id).collect();
    assert_eq!(panes, ids);
}
