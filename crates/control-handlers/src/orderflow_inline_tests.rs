use super::*;
use quantick_orderflow::projection::GapPrimitive;
use quantick_stores::ui_state::PanelSection;
use std::cell::Cell;

/// One tab with one pane, on the facts these tests move.
#[derive(Default)]
struct Fake {
    config: HeatmapConfig,
    status: Option<CaptureStatus>,
    footprint: FootprintConfig,
    gaps: Vec<GapPrimitive>,
    held: Cell<Option<i64>>,
    panel: OrderFlowPanel,
    folds: AssetFolds,
}

impl OrderflowEngine for Fake {
    fn config(&self) -> &HeatmapConfig {
        &self.config
    }
    fn book(
        &self,
    ) -> (
        &CaptureStatus,
        Option<&BookLadder>,
        rust_decimal::Decimal,
        &[GapPrimitive],
    ) {
        let status = self.status.as_ref().expect("the fake has a status");
        (status, None, rust_decimal::Decimal::ONE, &self.gaps)
    }
    fn health(&self) -> &OrderflowHealth {
        unreachable!("the revision and these scopes read no health")
    }
    fn live_end_ms(&self) -> Option<i64> {
        None
    }
    fn book_held_at_ms(&self) -> Option<i64> {
        self.held.get()
    }
    fn bubbles(&self) -> BubblesStateSnapshot {
        unreachable!("the revision and these scopes read no bubbles")
    }
    fn flow_execution(&self) -> Option<FlowExecutionSnapshot> {
        None
    }
}

impl OrderflowPane for Fake {
    fn pane_id(&self) -> u64 {
        7
    }
    fn footprint_visible(&self) -> bool {
        false
    }
    fn footprint_overridden(&self) -> bool {
        false
    }
    fn footprint_config(&self) -> &FootprintConfig {
        &self.footprint
    }
    fn opening_scale(&self) -> OpeningScaleSnapshot {
        unreachable!("the revision and these scopes read no opening scale")
    }
    fn tape_age_at(&self, _now_ms: i64) -> Option<i64> {
        None
    }
    fn engine(&self) -> Option<&dyn OrderflowEngine> {
        Some(self)
    }
}

impl OrderflowPort for Fake {
    fn visit_orderflow_tabs(&self, visit: &mut dyn FnMut(u64, &[OrderflowPaneEntry<'_>])) {
        let side = PaneSideDto::Flow;
        visit(1, &[OrderflowPaneEntry { side, pane: self }]);
    }
    fn visit_orderflow_panels(&self, visit: &mut PanelVisit<'_>) {
        visit(1, "WIN", (&self.panel, true), &self.folds);
    }
}

fn fake() -> Fake {
    Fake {
        status: Some(CaptureStatus::Connecting),
        ..Fake::default()
    }
}

#[test]
fn the_revision_moves_with_the_books_gaps_and_a_held_book() {
    let mut port = fake();
    let before = revision(&port);
    assert!(before == revision(&port));
    port.gaps.push(GapPrimitive {
        from_generation: None,
        to_generation: None,
        x0: 0.0,
        x1: 0.1,
        reason: "sequence_gap".to_owned(),
        lead_span: None,
    });
    let gapped = revision(&port);
    assert!(gapped != before, "a gap the heatmap scope reports");
    port.held.set(Some(5_000));
    assert!(revision(&port) != gapped, "a book held");
}

#[test]
fn the_settings_scope_reads_the_tab_and_the_revision_moves_with_it() {
    let mut port = fake();
    let before = revision(&port);
    port.panel.open_on(None);
    port.folds.set("WIN", PanelSection::L2, false);
    assert!(revision(&port) != before);
    let rows = settings_rows(&port);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].asset, "WIN");
    assert!(rows[0].open && !rows[0].l2_open && rows[0].bubbles_open);
}

#[test]
fn the_heatmap_scope_carries_the_book_held() {
    let port = fake();
    assert_eq!(heatmap_state(&port).book_held_at_unix_ms, None);
    port.held.set(Some(5_000));
    assert_eq!(heatmap_state(&port).book_held_at_unix_ms, Some(5_000));
}
