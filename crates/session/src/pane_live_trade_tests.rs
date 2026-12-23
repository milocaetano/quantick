use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_chart::state::{BarConfiguration, BarSpec};
use quantick_chart_interaction::live_trade_plan::LiveTradePlan;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::{ChartPoint, DRAWING_TOOLS, RECTANGLE_TOOL_ID};
use quantick_engine::{Side, Trade};
use quantick_indicators::javascript::fake::{FAKE_RUNTIME, STEADY};
use quantick_stores::alerts::Source;
use quantick_stores::script_alarms::{AlarmLabels, SourceRef};
use quantick_strategy::presets::StoredPreset;
use quantick_workspace::drawing_identity;
use rust_decimal::Decimal;

use super::*;
use crate::market::TabMarket;
use crate::pane_core::test_support::ChartPane;
use crate::script_strategies::{ArmSpec, ScriptArm};

const FLOW: u64 = 1;
const MINUTE_MS: i64 = 60_000;
const SYMBOL: &str = "TESTUSDT";

/// What the print's owners heard, in the order they heard it.
#[derive(Debug, PartialEq)]
enum Heard {
    Paper,
    /// Pane `id`'s alert facts: the close slot (`None` for the print
    /// itself), and whether each of its marks is a known mirror.
    Pane {
        id: u64,
        close: Option<usize>,
        mirrors: Vec<bool>,
    },
}

type Log = Rc<RefCell<Vec<Heard>>>;

/// A host pane: the core and the layout key its marks are scoped by.
struct Pane {
    core: ChartPane,
    key: Option<DrawingKey>,
}

impl StackPane for Pane {
    type Threads = TestThreads;
    type Flow = ();
    fn core(&self) -> &PaneCore<TestThreads, ()> {
        &self.core
    }
    fn core_mut(&mut self) -> &mut PaneCore<TestThreads, ()> {
        &mut self.core
    }
}

struct Paper {
    tab: TabPaper<PaperAccount>,
    log: Log,
}

impl PrintPaper for Paper {
    type Account = PaperAccount;
    fn on_print(&mut self, trade: &Trade) {
        RefCell::borrow_mut(&self.log).push(Heard::Paper);
        self.tab.on_trade(trade);
    }
    fn tab_paper(&mut self) -> &mut TabPaper<PaperAccount> {
        &mut self.tab
    }
}

struct Ear(Log);

impl pane_alerts::Observer for Ear {
    fn reset(&mut self, _: quantick_alerts::ResetReason) {}
    fn source(&mut self, _: Source<'_>) {}
    fn pane(&mut self, facts: pane_alerts::Facts<'_>, observation: Option<Observation<'_>>) {
        let observation = observation.expect("a print is observed with its trade");
        RefCell::borrow_mut(&self.0).push(Heard::Pane {
            id: facts.id,
            close: observation.close.map(|(_, slot)| slot),
            mirrors: facts.drawings.map(|drawing| drawing.known_mirror).collect(),
        });
    }
}

/// A tab's owners around a flow pane cutting every three prints and
/// `context` minute charts, ids `200..`.
struct Tab {
    paper: Paper,
    flow: Pane,
    context: Vec<Pane>,
    labels: AlarmLabels,
    market: TabMarket<DrawingId>,
    log: Log,
    prints: u64,
}

impl Tab {
    fn new(context: u64) -> Self {
        let log = Log::default();
        let pane = |core| Pane { core, key: None };
        Self {
            paper: Paper {
                tab: TabPaper::new(PaperAccount::with_trades_dir(PathBuf::new())),
                log: log.clone(),
            },
            flow: pane(ChartPane::flow(FLOW, BarSpec::Tick(3), SYMBOL.to_owned())),
            context: (0..context)
                .map(|slot| pane(ChartPane::time(200 + slot, MINUTE_MS)))
                .collect(),
            labels: AlarmLabels::default(),
            market: TabMarket::default(),
            log,
            prints: 0,
        }
    }

    /// One print a minute after the last, through the validated plan;
    /// what its owners heard.
    fn print(&mut self) -> Vec<Heard> {
        self.print_at(100)
    }

    /// [`Self::print`] at `price`.
    fn print_at(&mut self, price: i64) -> Vec<Heard> {
        self.prints += 1;
        let trade = Trade {
            agg_id: self.prints,
            timestamp_ms: 1_700_000_000_000 + self.prints as i64 * MINUTE_MS,
            price: Decimal::from(price),
            quantity: Decimal::ONE,
            side: Side::Buy,
        };
        let mut ear = Ear(self.log.clone());
        let mut owners = StackPrint {
            paper: &mut self.paper,
            stack: PaneStackMut {
                flow: &mut self.flow,
                context: &mut self.context,
            },
            observer: &mut ear,
            received_at_ms: trade.timestamp_ms,
            alarms: self.labels.on(SourceRef::Live("feed"), SYMBOL),
            drawings_key: |pane| pane.key.as_ref(),
        };
        (self.market).execute_live_trade(&trade, LiveTradePlan::stages(), &mut owners, 0);
        self.log.take()
    }

    fn stack(&mut self) -> PaneStackMut<'_, Pane> {
        PaneStackMut {
            flow: &mut self.flow,
            context: &mut self.context,
        }
    }
}

fn pane(id: u64, close: Option<usize>) -> Heard {
    Heard::Pane {
        id,
        close,
        mirrors: Vec::new(),
    }
}

/// A rectangle over bars `0..=50` on `pane`; its id.
fn rectangle(pane: &mut Pane) -> DrawingId {
    let tool = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == RECTANGLE_TOOL_ID)
        .expect("the rectangle tool is registered");
    let drawings = &mut pane.core.drawings;
    drawings.place(tool, ChartPoint::at_time(0.0, 99.0, None));
    drawings.place(tool, ChartPoint::at_time(50.0, 101.0, None));
    drawings.items().last().expect("placed").id
}

#[test]
fn a_print_reaches_the_paper_then_every_pane_flow_first() {
    let mut tab = Tab::new(2);
    assert_eq!(
        tab.print(),
        [
            Heard::Paper,
            pane(FLOW, None),
            pane(200, None),
            pane(201, None)
        ]
    );
}

/// The label is fixed when the script rings: the chart is its own pane's, and
/// a market the tab moves to before the window delivers does not rename it.
#[test]
fn each_ring_is_labelled_with_its_own_panes_chart() {
    const SPAN_MS: i64 = 5 * MINUTE_MS;
    let mut tab = Tab::new(0);
    let core = ChartPane::time(200, SPAN_MS);
    tab.context.push(Pane { core, key: None });
    for (pane_id, script) in [(FLOW, "flow.js"), (200, "context.js")] {
        let request = ScriptArm {
            pane_id,
            script,
            source: STEADY.source,
            runtime: Some(&FAKE_RUNTIME),
            spec: ArmSpec::alarm(Side::Buy),
        };
        let armed = (tab.market.strategies).arm_script(request, |_| Vec::new());
        armed.expect("the alarm arms");
    }
    for price in 100..112 {
        tab.print_at(price);
    }
    let _ = (tab.labels.on(SourceRef::Live("other"), "ELSEWHERE")).tag(BarSpec::Tick(3).into());
    let rings: std::collections::BTreeSet<_> = (tab.market.drain_rings())
        .map(|ring| tab.labels.raise(ring).expect("a ring keeps its label"))
        .map(|raised| (raised.alarm.indicator, raised.symbol, raised.chart))
        .collect();
    let label = |script: &str, chart: BarSpec| {
        let chart = BarConfiguration::from(chart).caption();
        (script.to_owned(), SYMBOL.to_owned(), chart)
    };
    let expected = [
        label("flow.js", BarSpec::Tick(3)),
        label("context.js", BarSpec::Time(SPAN_MS)),
    ];
    assert_eq!(rings, expected.into());
}

#[test]
fn alerts_hear_each_close_then_the_print_once_per_pane() {
    let mut tab = Tab::new(1);
    tab.print();
    assert_eq!(
        tab.print(),
        [
            Heard::Paper,
            pane(FLOW, None),
            pane(200, Some(0)),
            pane(200, None)
        ],
        "the minute chart closes its first bar; the flow pane has not"
    );
    assert_eq!(
        tab.print(),
        [
            Heard::Paper,
            pane(FLOW, Some(0)),
            pane(FLOW, None),
            pane(200, Some(1)),
            pane(200, None)
        ],
        "both close, each heard before its print"
    );
}

/// The strategies see every pane's own drawings: an instance on the flow
/// pane and one on a context chart both survive a close, and the one whose
/// drawing the context chart lost dies with it.
#[test]
fn strategies_evaluate_over_flow_then_context_cores() {
    let mut tab = Tab::new(2);
    for _ in 0..4 {
        tab.print();
    }
    let form = StoredPreset::starting_point(Side::Sell);
    let mut strategies = std::mem::take(&mut tab.market.strategies);
    let mut arm = |tab: &mut Tab, side, drawing| {
        let stack = tab.stack();
        let armed = stack.arm_strategy(side, &mut strategies, drawing, &form, "s".to_owned());
        armed.expect("a live region arms");
    };
    let on_flow = rectangle(&mut tab.flow);
    arm(&mut tab, PaneSide::Flow, on_flow);
    let kept = rectangle(&mut tab.context[0]);
    arm(&mut tab, PaneSide::Time(0), kept);
    let lost = rectangle(&mut tab.context[1]);
    arm(&mut tab, PaneSide::Time(1), lost);
    tab.market.strategies = strategies;
    tab.context[1].core.drawings.delete_all();

    tab.print();
    let rides = |id, drawing| {
        let anchors = tab.market.strategies.anchors(id);
        anchors.is_some_and(|anchors| anchors.for_drawing(drawing).is_some())
    };
    assert!(rides(FLOW, on_flow), "the flow pane's drawing is found");
    assert!(rides(200, kept), "so is the context chart's own");
    assert!(
        !rides(201, lost),
        "a drawing its chart lost drops its instance"
    );
}

#[test]
fn a_pane_without_a_drawings_key_still_reports_facts() {
    let mut tab = Tab::new(1);
    let key = DrawingKey::of_pane("feed", SYMBOL.to_owned(), None);
    for pane in [&mut tab.flow, &mut tab.context[0]] {
        let drawing = rectangle(pane);
        let held = drawing_identity::issue("w", &key, drawing.0, "e").expect("issued");
        pane.core.drawings.items_mut()[0].durable_identity = Some(held);
    }
    tab.flow.key = Some(key);
    let mirrored = |mirrors| Heard::Pane {
        id: FLOW,
        close: None,
        mirrors,
    };
    let unkeyed = Heard::Pane {
        id: 200,
        close: None,
        mirrors: vec![false],
    };
    assert_eq!(tab.print(), [Heard::Paper, mirrored(vec![true]), unkeyed]);
}

/// The retest flow: a sell preset with the retest option armed on a region,
/// a force bar cutting below it rests a limit at the cut edge; the tape
/// reaching the target first removes the order, no trade, and the badge
/// says so. Moved from the app's `workspaces_tests`.
#[test]
fn a_cut_with_the_retest_preset_rests_a_limit_and_cancels_at_the_target() {
    use quantick_strategy::{ArmedState, DisarmReason};
    let mut tab = Tab::new(0);
    let tool = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == RECTANGLE_TOOL_ID)
        .expect("the rectangle tool is registered");
    let drawings = &mut tab.flow.core.drawings;
    drawings.place(tool, ChartPoint::at_time(0.0, 105.0, None));
    drawings.place(tool, ChartPoint::at_time(30.0, 115.0, None));
    let drawing = drawings.items()[0].id;
    let mut form = StoredPreset::starting_point(Side::Sell);
    form.window = 3;
    form.min_range = "0".to_owned();
    form.on_break = "retest_limit".to_owned();
    let mut strategies = std::mem::take(&mut tab.market.strategies);
    let armed = (tab.stack()).arm_strategy(
        PaneSide::Flow,
        &mut strategies,
        drawing,
        &form,
        "BF retest".to_owned(),
    );
    armed.expect("the retest form compiles");
    tab.market.strategies = strategies;
    // Three-print bars: 110 to 109, 109 to 108, then a force bar of body 4
    // over an average of 2, closing below the 105 edge with range 4: TP 100.
    for [open, close] in [[110, 109], [109, 108], [108, 104]] {
        for price in [open, open, close] {
            tab.print_at(price);
        }
    }
    let state = |tab: &Tab| {
        let anchors = tab.market.strategies.anchors(FLOW).expect("anchors");
        let armed = &anchors.for_drawing(drawing).expect("instance").armed;
        (armed.state().clone(), armed.status_line())
    };
    let paper = &tab.paper.tab;
    assert_eq!(paper.working_orders().len(), 1, "the limit rests");
    let (fired, _) = state(&tab);
    assert!(
        matches!(fired, ArmedState::Fired { retest: true, .. }),
        "a resting retest, got {fired:?}"
    );
    tab.print_at(100);
    let paper = &tab.paper.tab;
    assert!(paper.working_orders().is_empty(), "the target removed it");
    assert!(paper.is_flat(), "no trade happened");
    let (stopped, said) = state(&tab);
    assert_eq!(
        stopped,
        ArmedState::Disarmed {
            reason: DisarmReason::TargetBeforeRetest
        }
    );
    assert_eq!(said, "target hit before retest");
}

/// A band that visibly runs back to the chart's left edge is a region the
/// strategy seat reads as active there too, as `extend_right` is forward.
#[test]
fn extend_left_makes_the_region_active_before_its_left_anchor() {
    let rectangle = DrawingTool::by_id(RECTANGLE_TOOL_ID).expect("registered");
    let mut drawings = Drawings::default();
    drawings.place(rectangle, ChartPoint::at_time(5.0, 100.0, None));
    drawings.place(rectangle, ChartPoint::at_time(8.0, 110.0, None));
    let id = drawings.items()[0].id;
    let active = |drawings: &Drawings<DrawingTool>| {
        drawing_region(drawings, id, 2)
            .expect("the region is testable")
            .1
    };
    assert!(
        !active(&drawings),
        "before the left anchor the region waits"
    );
    drawings.items_mut()[0]
        .payload
        .as_any_mut()
        .downcast_mut::<quantick_drawings::RectanglePayload>()
        .expect("a rectangle carries a rectangle payload")
        .extend_left = true;
    assert!(active(&drawings), "extended left, it is active there");
}
