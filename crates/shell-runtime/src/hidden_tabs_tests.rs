//! Tabs nobody looks at, on the test shell: whose picture is asked for, and
//! that the first frame of a switch then has heat.

use std::time::Instant;

use quantick_chart::geometry::PixelRect;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_orderflow::engine::VisibleOrderflow;

use quantick_session::pane_core::PaneHand;
use quantick_session::pane_flow::VisibleBarTimeline;
use quantick_session::pane_flow::test_support::open_book;
use quantick_session::pane_stack::DrawnChart;
use quantick_session::tab::test_support::{FakePort, TestShell, trade};
use quantick_session::tab_core::Now;
use quantick_workspace::arrangement::TabId;

use super::*;
use crate::scratch::ScratchDir;
use crate::workspace_runtime::WORKSPACE_ID;

type Tabs = Arrangement<Tab<TestShell>>;

/// `count` tabs, each with prints and a book; the first is on screen.
fn tabs(dir: &ScratchDir, count: u64) -> Tabs {
    let mut tabs = Arrangement::new(WORKSPACE_ID, TabId(0), tab(dir, 0));
    for id in 1..count {
        let plan = tabs.plan_open();
        tabs.append(plan, tab(dir, id));
    }
    tabs.select(0);
    let area = PixelRect {
        left: 0.0,
        right: 900.0,
        top: 0.0,
        bottom: 600.0,
    };
    tabs.runtime_mut(0).flow_pane.chart_drawn_at(DrawnChart {
        area,
        candles_right: None,
    });
    tabs
}

fn tab(dir: &ScratchDir, id: u64) -> Tab<TestShell> {
    let now = Now {
        at: Instant::now(),
        wall_ms: 0,
    };
    let (feed, symbol) = ("binance".into(), "TESTUSDT".into());
    let spec = TICK.of(50);
    let port = FakePort::default();
    let mut tab =
        Tab::<TestShell>::new(id, feed, symbol, spec, port, dir.join(id.to_string()), now);
    let (print, last) = (trade(1), trade(40));
    let pane = &mut tab.flow_pane;
    pane.series.state.ingest_live(&print);
    pane.series.state.ingest_live(&last);
    let flow = pane.orderflow.as_mut().expect("a tape");
    open_book(flow, &print, last.timestamp_ms);
    flow.record_trade(&print);
    flow.record_trade(&last);
    tab
}

/// Which tabs hold a picture.
fn pictured(tabs: &mut Tabs) -> Vec<bool> {
    let flows = tabs.iter_mut().map(|tab| {
        let flow = tab.flow_pane.orderflow.as_mut().expect("a tape");
        flow.flush_for_test();
        flow.published().frame.is_some()
    });
    flows.collect()
}

/// One hidden tab a second, none while the hand works on the chart.
#[test]
fn hidden_tabs_take_turns_and_wait_for_a_still_hand() {
    let dir = ScratchDir::new("hidden-turns");
    let (mut tabs, mut hidden) = (tabs(&dir, 3), HiddenTabs::default());
    let hand = |tabs: &mut Tabs, busy| {
        let hand = PaneHand {
            busy,
            ..PaneHand::default()
        };
        tabs.runtime_mut(0).flow_pane.take_hand(hand);
    };
    hand(&mut tabs, true);
    hidden.prepare(&mut tabs, 10_000);
    assert_eq!(pictured(&mut tabs), [false; 3], "the hand works");
    hand(&mut tabs, false);
    hidden.prepare(&mut tabs, 11_000);
    assert_eq!(pictured(&mut tabs), [false, true, false]);
    hidden.prepare(&mut tabs, 11_999);
    assert_eq!(pictured(&mut tabs), [false, true, false], "too soon");
    hidden.prepare(&mut tabs, 12_000);
    assert_eq!(pictured(&mut tabs), [false, true, true]);
}

/// The first frame that shows a tab has its heat, on its bars and its tape.
#[test]
fn a_tab_never_shown_has_heat_on_its_first_frame() {
    let dir = ScratchDir::new("hidden-first");
    let heat = |frame: &VisibleOrderflow| {
        let lane = frame.bar_slots() as f64 / frame.slot_count as f64;
        let mut cells = frame.projection.heat_cells();
        let on_bars = cells.any(|cell| cell.x0 < lane - 1e-9);
        let mut cells = frame.projection.heat_cells();
        (on_bars, cells.any(|cell| cell.x1 > lane + 1e-9))
    };
    for prepared in [false, true] {
        let (mut tabs, mut hidden) = (tabs(&dir, 2), HiddenTabs::default());
        pictured(&mut tabs);
        if prepared {
            hidden.prepare(&mut tabs, 10_000);
        }
        pictured(&mut tabs);
        let pane = &mut *tabs.runtime_mut(1).flow_pane;
        let bar = pane.series.state.partial();
        let timeline = VisibleBarTimeline::new(1, 0, &[], bar);
        let axis = (0.0, 1_000.0);
        let shown = (pane.orderflow.as_mut().expect("a tape")).project_visible(
            timeline,
            true,
            true,
            None,
            axis,
            None,
            &mut (),
        );
        let heat = shown.map_or((false, false), |frame| heat(&frame));
        assert_eq!(heat, (prepared, prepared), "on its bars, on its tape");
    }
}
