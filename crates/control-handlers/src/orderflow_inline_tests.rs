#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use super::*;
use quantick_orderflow::projection::GapPrimitive;
use quantick_workspace::orderflow_panel::PanelSection;
use std::cell::Cell;

/// One tab with one pane, on the facts these tests move.
#[derive(Default)]
struct Fake {
    /// Whether the pane has an order-flow engine at all.
    detached: bool,
    /// Whether the footprint shows, and whether this pane overrides the
    /// workspace's footprint setup.
    footprint_shown: bool,
    footprint_own: bool,
    /// What the engine reports of its health; the tape scope reads it.
    health: Option<OrderflowHealth>,
    /// Every "now" the tape's age was asked at.
    aged_at: std::cell::RefCell<Vec<i64>>,
    config: HeatmapConfig,
    status: Option<CaptureStatus>,
    footprint: FootprintConfig,
    words: Option<FootprintWords>,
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
        self.health
            .as_ref()
            .expect("a test reading the tape sets a health")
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
        self.footprint_shown
    }
    fn footprint_overridden(&self) -> bool {
        self.footprint_own
    }
    fn footprint_config(&self) -> &FootprintConfig {
        &self.footprint
    }
    fn footprint_words(&self) -> Option<&FootprintWords> {
        self.words.as_ref()
    }
    fn opening_scale(&self) -> OpeningScaleSnapshot {
        OpeningScaleSnapshot::default()
    }
    fn tape_age_at(&self, now_ms: i64) -> Option<i64> {
        self.aged_at.borrow_mut().push(now_ms);
        Some(60_000)
    }
    fn engine(&self) -> Option<&dyn OrderflowEngine> {
        (!self.detached).then_some(self as &dyn OrderflowEngine)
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
    port.folds.set("WIN", PanelSection::L2, true);
    assert!(revision(&port) != before);
    let rows = settings_rows(&port);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].asset, "WIN");
    assert!(rows[0].open && rows[0].l2_open && !rows[0].bubbles_open);
}

#[test]
fn the_heatmap_scope_carries_the_book_held() {
    let port = fake();
    assert_eq!(heatmap_state(&port).book_held_at_unix_ms, None);
    port.held.set(Some(5_000));
    assert_eq!(heatmap_state(&port).book_held_at_unix_ms, Some(5_000));
}

/// The line the chart does not write is read here whole, its warning beside it.
#[test]
fn the_footprint_scope_carries_what_the_last_frame_said() {
    let mut port = fake();
    let context = CaptureContext {
        captured_at_unix_ms: 0,
    };
    let read = |port: &Fake| {
        let mut read = project_footprint(port, context).tabs.remove(0);
        let pane = read.panes.remove(0);
        (pane.legend, pane.warning)
    };
    assert_eq!(read(&port), (None, None));
    let before = revision(&port);
    port.words = Some(FootprintWords {
        legend: "footprint · marks".to_owned(),
        warning: Some("Only the strongest 24 zones are marked".to_owned()),
    });
    assert_eq!(read(&port), (None, None), "its layer is off");
    port.footprint_shown = true;
    let words = port.words.clone().expect("just set");
    assert_eq!(read(&port), (Some(words.legend), words.warning));
    assert!(revision(&port) != before);
}

/// Each footprint style crosses under the name the schema declares, beside
/// the pane's own layer state and the ratio as an exact decimal string.
#[test]
fn the_footprint_scope_names_every_style_as_the_schema_does() {
    let context = CaptureContext {
        captured_at_unix_ms: 0,
    };
    let mut port = fake();
    for (shown, own) in [(false, false), (true, false), (false, true)] {
        port.footprint_shown = shown;
        port.footprint_own = own;
        let read = serde_json::to_value(project_footprint(&port, context)).expect("serializes");
        let pane = &read["tabs"][0]["panes"][0];
        assert_eq!(
            (&pane["visible"], &pane["overridden"]),
            (&shown.into(), &own.into()),
            "the pane's own footprint facts cross as they are"
        );
    }
    for (style, name) in [
        (FootprintStyle::Split, "split"),
        (FootprintStyle::Ladder, "ladder"),
        (FootprintStyle::BidAsk, "bid_ask"),
        (FootprintStyle::Cluster, "cluster"),
        (FootprintStyle::Auto, "auto"),
    ] {
        port.footprint.style = style;
        let read = serde_json::to_value(project_footprint(&port, context)).expect("serializes");
        let pane = &read["tabs"][0]["panes"][0];
        assert_eq!(pane["setup"]["style"], name, "{style:?}");
        assert!(pane["setup"]["imbalance_ratio"].is_string(), "{style:?}");
    }
}

/// The tape's age is asked at the capture's own instant: handing the newest
/// print in as "now" compares it with itself and answers zero forever.
#[test]
fn the_tape_age_is_measured_at_the_capture_instant() {
    let port = Fake {
        health: Some(quantick_orderflow::engine::BookEngine::new("WIN").health()),
        ..fake()
    };
    let context = CaptureContext {
        captured_at_unix_ms: 1_700_000_060_000,
    };
    let tape = project_tape(&port, context);
    assert_eq!(*port.aged_at.borrow(), [1_700_000_060_000]);
    let state = tape.tabs[0].panes[0].tape.as_ref().expect("an engine");
    assert_eq!(state.age_ms, Some(60_000));
}

/// A pane with no engine says so on every engine-backed scope, with the
/// reason, rather than an empty book that would read as a silent venue.
#[test]
fn every_engine_scope_states_the_absent_engine_and_publishes_nothing() {
    let port = Fake {
        detached: true,
        ..fake()
    };
    let context = CaptureContext {
        captured_at_unix_ms: 0,
    };
    let reads = [
        ("tape", serde_json::to_value(project_tape(&port, context))),
        (
            "bubbles",
            serde_json::to_value(project_bubbles(&port, context)),
        ),
        (
            "heatmap",
            serde_json::to_value(project_heatmap(&port, context)),
        ),
        ("book", serde_json::to_value(project_l2(&port, context))),
    ];
    for (payload, read) in reads {
        let pane = &read.expect("serializes")["tabs"][0]["panes"][0];
        assert_eq!(pane["engine"]["available"], false, "{payload}");
        assert_eq!(pane["engine"]["reason"], NO_ENGINE, "{payload}");
        assert!(pane[payload].is_null(), "no {payload} without an engine");
    }
    assert!(port.aged_at.borrow().is_empty(), "no age without a tape");
}
