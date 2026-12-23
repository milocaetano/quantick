//! The annotate handlers driven through a fake window's panes and a fake
//! access, with no application behind them.

use quantick_chart_interaction::annotation::slot_at_position;
use quantick_chart_interaction::quick_range::Action;
use quantick_control::annotation::{TREND_LINE_TOOL_ID, ZONE_CAPABILITY_ID};
use quantick_control_host::actions::ActionRegistry;
use quantick_operability::{Mapping, Source};
use serde_json::json;

use super::tools::*;
use super::*;
use crate::test_support::FakeAccess;
use crate::test_support::FakeWindow as Actors;

/// One pane over three one-second bars opening at 1 s, 2 s and 3 s.
struct FakePane {
    id: u64,
    scope_ready: bool,
    opens: Vec<i64>,
    drawings: Drawings<DrawingTool>,
    sweeps: usize,
    /// The CVD pane is a collapsed strip: shown, but taking no anchor.
    cvd_collapsed: bool,
    /// A chart that does not cut by time projects a time past its newest
    /// bar at this many milliseconds per slot; `None` names none there.
    projected_step: Option<i64>,
}

impl FakePane {
    fn new(id: u64) -> Self {
        Self {
            id,
            scope_ready: true,
            opens: vec![1_000, 2_000, 3_000],
            drawings: Drawings::default(),
            sweeps: 0,
            cvd_collapsed: false,
            projected_step: None,
        }
    }
}

impl AnnotatedPane for FakePane {
    fn drawing_scope_ready(&self) -> bool {
        self.scope_ready
    }
    fn pane_id(&self) -> u64 {
        self.id
    }
    fn layout_id(&self) -> Option<u64> {
        None
    }
    fn pagination_revision(&self) -> u64 {
        0
    }
    fn slots(&self) -> usize {
        self.opens.len()
    }
    fn slot_at_time(&self, time_ms: i64) -> Option<usize> {
        self.opens.iter().rposition(|open| *open <= time_ms)
    }
    fn slot_open_time(&self, slot: usize) -> Option<i64> {
        self.opens.get(slot).copied()
    }
    fn anchor_time(&self, bar: f32) -> Option<i64> {
        slot_at_position(bar).and_then(|slot| self.slot_open_time(slot))
    }
    fn stamp(&self, point: &mut ChartPoint) {
        let past = |slot: usize| {
            let last = self.opens.len().checked_sub(1)?;
            let ahead = i64::try_from(slot.checked_sub(last)?).ok()?;
            Some(self.opens[last] + ahead * self.projected_step?)
        };
        point.time_ms = self.anchor_time(point.bar);
        point.time_projected = false;
        if point.time_ms.is_none() {
            point.time_ms = slot_at_position(point.bar).and_then(past);
            point.time_projected = point.time_ms.is_some();
        }
    }
    fn drawings(&self) -> &Drawings<DrawingTool> {
        &self.drawings
    }
    fn drawings_mut(&mut self) -> &mut Drawings<DrawingTool> {
        &mut self.drawings
    }
    fn sweep_orphans(&mut self) {
        self.sweeps += 1;
    }
    fn band_refusal(&self, band: &DrawingBand) -> Option<&'static str> {
        use quantick_drawings::gesture::{ABSENT_BAND_REFUSAL, COLLAPSED_BAND_REFUSAL};
        match band {
            DrawingBand::Price | DrawingBand::AllBands => None,
            band if *band == cvd() => self.cvd_collapsed.then_some(COLLAPSED_BAND_REFUSAL),
            _ => Some(ABSENT_BAND_REFUSAL),
        }
    }
}

/// The one indicator pane the fake pane shows.
fn cvd() -> DrawingBand {
    DrawingBand::Indicator(PaneKey {
        kind: "native.cvd".into(),
        ordinal: 0,
    })
}

/// One tab of id 7: its flow pane, and no context chart.
struct FakeWindow {
    flow: FakePane,
}

impl FakeWindow {
    fn new() -> Self {
        Self {
            flow: FakePane::new(70),
        }
    }
}

/// What the fake window lends for one call: its flow pane.
struct Lent<'a> {
    flow: &'a mut FakePane,
}

impl TabDirectory for Lent<'_> {
    fn active_tab_index(&self) -> usize {
        0
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        (tab_id == 7).then_some(0)
    }
    fn tab_id_at(&self, _index: usize) -> u64 {
        7
    }
}

impl AnnotateOwner for Lent<'_> {
    fn tab_count(&self) -> usize {
        1
    }
    fn drawing_side(&self, _index: usize) -> PaneSide {
        PaneSide::Flow
    }
    fn time_pane_count(&self, _index: usize) -> usize {
        0
    }
    fn sides(&self, _index: usize) -> Vec<PaneSide> {
        vec![PaneSide::Flow]
    }
    fn new_drawing(&self, _index: usize, _side: PaneSide, tool: DrawingTool) -> NewDrawing {
        NewDrawing::explicit(tool.default_style(), tool.default_payload())
    }
    fn pane_mut(&mut self, _index: usize, _side: PaneSide) -> &mut dyn AnnotatedPane {
        &mut *self.flow
    }
}

impl Lend<Annotate> for FakeWindow {
    fn lend(&mut self) -> Box<dyn AnnotateOwner + '_> {
        Box::new(Lent {
            flow: &mut self.flow,
        })
    }
}

fn call(
    window: &mut FakeWindow,
    access: &mut FakeAccess,
    capability_id: &str,
    input: Value,
) -> Result<Value, ControlError> {
    call_version(window, access, (capability_id, CAPABILITY_VERSION), input)
}

fn call_version(
    window: &mut FakeWindow,
    access: &mut FakeAccess,
    (capability_id, version): (&str, u32),
    input: Value,
) -> Result<Value, ControlError> {
    let mut registry = ActionRegistry::<FakeWindow, FakeAccess>::new();
    register(&mut registry).expect("the annotate descriptors are valid");
    let action = registry.lookup(capability_id, version).expect("registered");
    (action.handler)(window, access, &Actors::assistant(), &input)
}

fn assistant_author() -> Option<DrawingAuthor> {
    Some(DrawingAuthor {
        actor_kind: "agent".to_owned(),
        client_name: "fake assistant".to_owned(),
    })
}

#[test]
fn creation_waits_for_drawing_ownership_and_can_retry_without_side_effects() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    window.flow.scope_ready = false;
    let input = json!({
        "anchors": [{ "time_unix_ms": 2_500, "price": "101.5" }],
        "text": "owned note",
    });
    let error = call(&mut window, &mut access, LABEL_CAPABILITY_ID, input.clone()).unwrap_err();
    assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(error.retryable);
    assert!(window.flow.drawings.items().is_empty());
    assert!(access.events.is_empty());
    window.flow.scope_ready = true;
    call(&mut window, &mut access, LABEL_CAPABILITY_ID, input).unwrap();
    assert_eq!(window.flow.drawings.items().len(), 1);
    assert_eq!(access.events.len(), 1);
}

#[test]
fn a_label_call_and_its_drawing_intent_give_the_same_mark_and_effect() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    let input = json!({
        "anchors": [{ "time_unix_ms": 2_500, "price": "101.5" }],
        "text": "absorption",
        "name": "bid wall",
    });
    let answer = call(&mut window, &mut access, LABEL_CAPABILITY_ID, input).expect("placed");
    let answer: AnnotationResult = serde_json::from_value(answer).expect("a v1 result");

    let tool = DrawingTool::by_id("text").expect("registered");
    let mut mirror = Drawings::default();
    let effects = update(
        &mut mirror,
        DrawingIntent::Place(Placement {
            tool,
            points: vec![ChartPoint::at_time(1.5, 101.5, Some(2_000))],
            band: DrawingBand::Price,
            opening: window.lend().new_drawing(0, PaneSide::Flow, tool),
            author: assistant_author(),
            name: Some("bid wall".to_owned()),
            text: Some("absorption".to_owned()),
        }),
    );
    assert_eq!(window.flow.drawings.items(), mirror.items(), "one mark");
    assert_eq!(
        effects,
        [DrawingEffect::Placed {
            id: DrawingId(answer.annotation_id.get()),
            label: answer.label.clone(),
        }],
        "one effect, answered as the call's id and label"
    );
    assert_eq!(answer.tab_id.get(), 7);
    assert_eq!(answer.pane_id.get(), 70);
    assert_eq!(access.events.len(), 1, "one created event");

    let id = DrawingId(answer.annotation_id.get());
    let removal = json!({ "annotation_id": answer.annotation_id });
    let removed = call(&mut window, &mut access, REMOVE_CAPABILITY_ID, removal).expect("removed");
    assert_eq!(removed["removed"], true);
    assert_eq!(
        update(&mut mirror, DrawingIntent::RemoveAuthored(id)),
        [DrawingEffect::Removed { id }]
    );
    assert_eq!(window.flow.drawings.items(), mirror.items(), "both gone");
    assert_eq!(window.flow.sweeps, 1, "what rode the mark is let go");
    assert_eq!(access.events.len(), 2, "one removed event");
}

#[test]
fn horizontal_levels_and_their_intent_place_the_same_lines() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    let input = json!({
        "anchors": [
            { "time_unix_ms": 3_000, "bar_position": "2.5", "price": "99" },
            { "time_unix_ms": 1_000, "bar_position": "0.5", "price": "101" },
        ],
    });
    let answer = call(
        &mut window,
        &mut access,
        HORIZONTAL_LEVELS_CAPABILITY_ID,
        input,
    )
    .expect("placed");
    let first = &answer["annotations"][0]["anchors"][0];
    assert_eq!(first["slot"], "0", "the earlier bar");
    assert_eq!(first["price"], "101", "the top price first");

    let tool = DrawingTool::by_id(HORIZONTAL_LINE_TOOL_ID).expect("registered");
    let mut line = |price| Placement {
        tool,
        points: vec![ChartPoint::at_time(0.5, price, Some(1_000))],
        band: DrawingBand::Price,
        opening: window.lend().new_drawing(0, PaneSide::Flow, tool),
        author: assistant_author(),
        name: None,
        text: None,
    };
    let mut mirror = Drawings::default();
    let effects = update(
        &mut mirror,
        DrawingIntent::PlaceAll(vec![line(101.0), line(99.0)]),
    );
    assert_eq!(window.flow.drawings.items(), mirror.items());
    assert_eq!(effects.len(), 2);
    assert_eq!(
        access.events.len(),
        2,
        "each line journaled as its own object"
    );
}

#[test]
fn horizontal_levels_journal_each_line_in_order_and_undo_as_one_step() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    let input = json!({
        "anchors": [
            { "time_unix_ms": 1_000, "bar_position": "0.5", "price": "101" },
            { "time_unix_ms": 3_000, "bar_position": "2.5", "price": "99" },
        ],
    });
    let result = call(
        &mut window,
        &mut access,
        HORIZONTAL_LEVELS_CAPABILITY_ID,
        input,
    )
    .expect("placed");
    let placed: Vec<_> = result["annotations"]
        .as_array()
        .expect("a set")
        .iter()
        .map(|annotation| annotation["annotation_id"].clone())
        .collect();
    assert_eq!(placed.len(), 2);
    let journaled: Vec<_> = access
        .events
        .iter()
        .map(|event| {
            assert_eq!(event.kind.as_str(), ANNOTATION_CREATED_EVENT_KIND);
            let annotation = &event.payload["annotation"];
            assert_eq!(annotation["tool_id"], HORIZONTAL_LINE_TOOL_ID);
            assert!(
                annotation.get("annotations").is_none(),
                "one line, not a set"
            );
            annotation["annotation_id"].clone()
        })
        .collect();
    assert_eq!(
        journaled, placed,
        "one standard event per line, in placement order"
    );

    let drawings = &mut window.flow.drawings;
    let lines = drawings.items().to_vec();
    assert_eq!(lines.len(), 2);
    assert!(drawings.undo());
    assert!(drawings.items().is_empty(), "one undo removes both lines");
    assert!(drawings.redo());
    assert_eq!(drawings.items(), &lines[..], "one redo restores both");
}

#[test]
fn each_shape_capability_places_its_own_tool() {
    let anchor =
        |time: i64, bar: &str| json!({ "time_unix_ms": time, "bar_position": bar, "price": "100" });
    for (capability, tool, count) in [
        (
            (RECTANGLE_CAPABILITY_ID, CAPABILITY_VERSION),
            "rectangle",
            2,
        ),
        (
            (TREND_LINE_CAPABILITY_ID, CAPABILITY_VERSION),
            "trend-line",
            2,
        ),
        (
            (PARALLEL_CHANNEL_CAPABILITY_ID, CAPABILITY_VERSION),
            "parallel-channel",
            3,
        ),
        (
            (FIB_RETRACEMENT_CAPABILITY_ID, CAPABILITY_VERSION),
            "fib-retracement",
            2,
        ),
        (
            (FIB_PROJECTION_CAPABILITY_ID, CAPABILITY_VERSION),
            "fib-extension",
            2,
        ),
        (
            (PROFILE_CAPABILITY_ID, PROFILE_CAPABILITY_VERSION),
            "fixed-range-profile",
            2,
        ),
    ] {
        let mut window = FakeWindow::new();
        let anchors = [
            anchor(1_000, "0.5"),
            anchor(3_000, "2.5"),
            anchor(2_000, "1.5"),
        ];
        let input = json!({ "anchors": anchors[..count] });
        let result = call_version(&mut window, &mut FakeAccess::default(), capability, input)
            .expect("placed");
        assert_eq!(result["tool_id"], tool, "{}", capability.0);
        let placed = window.flow.drawings.items();
        assert_eq!(placed.len(), 1, "{}", capability.0);
        assert_eq!(placed[0].points.len(), count, "{}", capability.0);
        assert_eq!(placed[0].author, assistant_author(), "{}", capability.0);
    }
}

/// Each rail tool the later shapes and the v1 arrow and zone dock:
/// (capability, version, tool, anchors, whether its anchors are v1
/// market-time ones).
const LATER_SHAPES: [(&str, u32, &str, usize, bool); 14] = [
    (ARROW_CAPABILITY_ID, CAPABILITY_VERSION, "arrow", 2, true),
    (ZONE_CAPABILITY_ID, CAPABILITY_VERSION, "rectangle", 2, true),
    (RAY_CAPABILITY_ID, CAPABILITY_VERSION, "ray", 2, false),
    (
        EXTENDED_LINE_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "extended-line",
        2,
        false,
    ),
    (
        ELLIPSE_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "ellipse",
        2,
        false,
    ),
    (
        MEASURE_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "measure",
        2,
        false,
    ),
    (
        DATE_RANGE_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "date-range",
        2,
        false,
    ),
    (
        PRICE_RANGE_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "price-range",
        2,
        false,
    ),
    (
        TRIANGLE_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "triangle",
        3,
        false,
    ),
    (
        HORIZONTAL_RAY_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "horizontal-ray",
        1,
        true,
    ),
    (
        VERTICAL_LINE_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "vertical-line",
        1,
        true,
    ),
    (
        ARROW_MARK_UP_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "arrow-mark-up",
        1,
        true,
    ),
    (
        ARROW_MARK_DOWN_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "arrow-mark-down",
        1,
        true,
    ),
    (
        ANCHORED_VWAP_CAPABILITY_ID,
        CAPABILITY_VERSION,
        "anchored-vwap",
        1,
        true,
    ),
];

#[test]
fn each_later_shape_places_attributed_refuses_and_removes() {
    let anchor = |v1: bool, time: i64, bar: &str| {
        if v1 {
            json!({ "time_unix_ms": time, "price": "100" })
        } else {
            json!({ "time_unix_ms": time, "bar_position": bar, "price": "100" })
        }
    };
    for (capability, version, tool, count, v1) in LATER_SHAPES {
        let anchors = [
            anchor(v1, 1_000, "0.5"),
            anchor(v1, 3_000, "2.5"),
            anchor(v1, 2_000, "1.5"),
        ];
        let input = |count: usize| json!({ "anchors": anchors[..count] });
        let mut window = FakeWindow::new();
        let mut access = FakeAccess::default();
        let at = (capability, version);

        let wrong = if count == 1 { 2 } else { count - 1 };
        let error = call_version(&mut window, &mut access, at, input(wrong))
            .expect_err("a wrong anchor count places nothing");
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{capability}");
        assert!(window.flow.drawings.items().is_empty(), "{capability}");

        let held = DrawingTool::by_id(TREND_LINE_TOOL_ID).expect("registered");
        let opening = window.lend().new_drawing(0, PaneSide::Flow, held);
        let point = ChartPoint::at_time(0.5, 100.0, None);
        let drawings = &mut window.flow.drawings;
        assert!(!drawings.place_with(held, &DrawingBand::Price, point, |_| opening));
        let error = call_version(&mut window, &mut access, at, input(count))
            .expect_err("the trader is mid-gesture");
        assert_eq!(
            error.code.as_str(),
            codes::CAPABILITY_UNAVAILABLE,
            "{capability}"
        );
        assert!(error.retryable, "{capability}");
        assert!(window.flow.drawings.items().is_empty(), "{capability}");
        assert_eq!(
            window.flow.drawings.draft_len(),
            1,
            "{capability}: their draft stays"
        );
        window.flow.drawings.cancel_draft();

        let result = call_version(&mut window, &mut access, at, input(count))
            .unwrap_or_else(|error| panic!("{capability}: {error:?}"));
        assert_eq!(result["tool_id"], tool, "{capability}");
        let placed = window.flow.drawings.items();
        assert_eq!(placed.len(), 1, "{capability}");
        assert_eq!(placed[0].points.len(), count, "{capability}");
        assert_eq!(placed[0].author, assistant_author(), "{capability}");
        assert_eq!(access.events.len(), 1, "{capability}: one created event");

        let removal = json!({ "annotation_id": result["annotation_id"] });
        let removed = call(&mut window, &mut access, REMOVE_CAPABILITY_ID, removal)
            .unwrap_or_else(|error| panic!("{capability}: {error:?}"));
        assert_eq!(removed["removed"], true, "{capability}");
        assert!(window.flow.drawings.items().is_empty(), "{capability}");
    }
}

#[test]
fn a_mark_drawn_by_hand_is_refused_and_stays() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess {
        replayed: Some((ActorKind::HumanUi, "trader".to_owned())),
        ..FakeAccess::default()
    };
    let input = json!({ "anchors": [{ "time_unix_ms": 1_000, "price": "100" }] });
    let answer = call(&mut window, &mut access, LABEL_CAPABILITY_ID, input).expect("placed");
    assert!(
        window.flow.drawings.items()[0].author.is_none(),
        "a replayed human run stamps nobody"
    );
    let removal = json!({ "annotation_id": answer["annotation_id"] });
    let error = call(&mut window, &mut access, REMOVE_CAPABILITY_ID, removal)
        .expect_err("the trader's mark is not the tier's to take");
    assert_eq!(error.code.as_str(), codes::PERMISSION_DENIED);
    assert_eq!(window.flow.drawings.items().len(), 1);
    assert_eq!(window.flow.sweeps, 0);
}

#[test]
fn a_draft_in_progress_refuses_before_anything_is_placed() {
    let mut window = FakeWindow::new();
    let tool = DrawingTool::by_id(TREND_LINE_TOOL_ID).expect("registered");
    let opening = window.lend().new_drawing(0, PaneSide::Flow, tool);
    let point = ChartPoint::at_time(0.5, 100.0, None);
    let band = quantick_drawings::DrawingBand::Price;
    assert!(
        !window
            .flow
            .drawings
            .place_with(tool, &band, point, |_| opening)
    );
    let input = json!({ "anchors": [{ "time_unix_ms": 1_000, "price": "100" }] });
    let error = call(
        &mut window,
        &mut FakeAccess::default(),
        LABEL_CAPABILITY_ID,
        input,
    )
    .expect_err("the trader is mid-gesture");
    assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(error.retryable);
    assert!(window.flow.drawings.items().is_empty());
    assert_eq!(
        window.flow.drawings.draft_len(),
        1,
        "their draft is untouched"
    );
}

#[test]
fn a_levels_call_that_cannot_place_leaves_no_drawing_and_no_journal_entry() {
    let mut window = FakeWindow::new();
    let tool = DrawingTool::by_id(TREND_LINE_TOOL_ID).expect("registered");
    let opening = window.lend().new_drawing(0, PaneSide::Flow, tool);
    let point = ChartPoint::at_time(0.5, 100.0, None);
    let band = quantick_drawings::DrawingBand::Price;
    assert!(
        !window
            .flow
            .drawings
            .place_with(tool, &band, point, |_| opening)
    );
    let mut access = FakeAccess::default();
    let input = json!({
        "anchors": [
            { "time_unix_ms": 3_000, "bar_position": "2.5", "price": "99" },
            { "time_unix_ms": 1_000, "bar_position": "0.5", "price": "101" },
        ],
    });
    let error = call(
        &mut window,
        &mut access,
        HORIZONTAL_LEVELS_CAPABILITY_ID,
        input,
    )
    .expect_err("the trader is mid-gesture");
    assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(error.retryable);
    assert!(window.flow.drawings.items().is_empty());
    assert!(access.events.is_empty(), "nothing journaled");
    assert_eq!(window.flow.drawings.draft_len(), 1, "their draft stays");
}

/// Three bars and a gap: no bar covers any time asked of it.
struct Gap;

impl Series for Gap {
    fn context(&self) -> RangeContext {
        RangeContext {
            owner: Owner {
                tab: 1,
                pane: 2,
                layout: None,
            },
            revision: 0,
        }
    }
    fn slots(&self) -> usize {
        3
    }
    fn slot_at_time(&self, _: i64) -> Option<usize> {
        None
    }
    fn open_time(&self, _: usize) -> Option<i64> {
        None
    }
    fn time_at_position(&self, _: f32) -> Option<i64> {
        None
    }
    fn draft_in_progress(&self) -> bool {
        false
    }
}

#[test]
fn v1_and_v2_answer_an_uncovered_anchor_with_one_message_and_remedy() {
    let v1 = slot_of(&Gap, 5).expect_err("v1 refuses a time no bar covers");
    let anchor = InputAnchor {
        bar: None,
        price: 1.0,
        time_ms: Some(5),
    };
    let v2 = resolver::resolve(&Gap, &[anchor], None, 1)
        .map_err(refused)
        .expect_err("v2 refuses the same anchor");
    assert_eq!(v1, v2, "two wire versions, one answer");
    assert_eq!(v2.message, "no bar on that chart covers the anchor time");
    assert_eq!(
        v2.context.next_steps,
        [
            "Read a bar's open_time_unix_ms from chart.window.read or the cursor, and anchor to that."
        ]
    );
}

/// A quick range measured on `band` over bars 0 and 2 of the fake pane.
fn range_on(action: Action, band: DrawingBand) -> PlaceRequest {
    let anchor =
        |bar: f32, price: f64, time_ms: i64| quantick_chart_interaction::quick_range::Anchor {
            bar,
            price,
            time_ms: Some(time_ms),
        };
    PlaceRequest {
        id: 1,
        action,
        context: RangeContext {
            owner: Owner {
                tab: 7,
                pane: 70,
                layout: None,
            },
            revision: 0,
        },
        anchors: [anchor(0.5, -1_250.0, 1_000), anchor(2.5, 830.5, 3_000)],
        band,
    }
}

#[test]
fn a_price_range_writes_no_band_and_reads_back_as_the_price_band() {
    let input = quick_range_input(
        &range_on(Action::TrendLine, DrawingBand::Price),
        PaneSide::Flow,
    )
    .expect("serializable");
    assert!(
        input.get("band").is_none(),
        "existing journals stay byte-equal"
    );
    let parsed: ChartAnnotationInput = serde_json::from_value(input).expect("a v2 input");
    assert_eq!(parsed.band, AnnotationBand::Price);
}

/// Each quick-range action names the call and version its gesture runs.
#[test]
fn each_quick_range_action_runs_its_own_call_at_its_published_version() {
    let rows = [
        (Action::Profile, PROFILE_CAPABILITY_ID, 2),
        (Action::Retracement, FIB_RETRACEMENT_CAPABILITY_ID, 1),
        (Action::Projection, FIB_PROJECTION_CAPABILITY_ID, 1),
        (Action::Rectangle, RECTANGLE_CAPABILITY_ID, 1),
        (Action::TrendLine, TREND_LINE_CAPABILITY_ID, 1),
        (
            Action::Horizontal,
            HORIZONTAL_LEVELS_CAPABILITY_ID,
            CAPABILITY_VERSION,
        ),
        (
            Action::Channel,
            PARALLEL_CHANNEL_CAPABILITY_ID,
            CAPABILITY_VERSION,
        ),
        (
            Action::LongPosition,
            LONG_POSITION_CAPABILITY_ID,
            CAPABILITY_VERSION,
        ),
        (
            Action::ShortPosition,
            SHORT_POSITION_CAPABILITY_ID,
            CAPABILITY_VERSION,
        ),
    ];
    assert_eq!(
        rows.map(|row| row.0),
        Action::ALL,
        "every action has its row"
    );
    for (action, id, version) in rows {
        let command = quick_range_command(action);
        assert_eq!((command.id, command.version), (id, version), "{action:?}");
        let call = by_hand(&range_on(action, DrawingBand::Price), PaneSide::Flow).unwrap();
        assert_eq!((call.id, call.version), (id, version), "{action:?} by hand");
    }
}

#[test]
fn a_cvd_range_places_a_cvd_trend_line_through_the_same_call() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    let input = quick_range_input(&range_on(Action::TrendLine, cvd()), PaneSide::Flow)
        .expect("serializable");
    assert_eq!(
        input["band"],
        json!({"indicator": {"kind": "native.cvd", "ordinal": 0}})
    );
    let answer = call(&mut window, &mut access, TREND_LINE_CAPABILITY_ID, input).expect("placed");
    let answer: ChartAnnotationResult = serde_json::from_value(answer).expect("a v2 result");
    assert_eq!(
        answer.band,
        AnnotationBand::Indicator {
            kind: "native.cvd".to_owned(),
            ordinal: 0
        },
        "the answer names the band it landed on"
    );
    let placed = &window.flow.drawings.items()[0];
    assert_eq!(
        placed.band,
        cvd(),
        "painted, hit and saved only on the CVD pane"
    );
    assert_eq!(
        placed.points[0].price, -1_250.0,
        "a CVD value, not a price tick"
    );
    assert_eq!(access.events.len(), 1);
}

#[test]
fn a_band_the_pane_does_not_show_is_refused_before_anything_is_placed() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    for band in [
        json!({"indicator": {"kind": "native.cvd", "ordinal": 1}}),
        json!({"indicator": {"kind": "native.delta", "ordinal": 0}}),
        json!({"indicator": {"kind": "native.cvd", "ordinal": 300}}),
    ] {
        let mut input =
            quick_range_input(&range_on(Action::Rectangle, cvd()), PaneSide::Flow).unwrap();
        input["band"] = band.clone();
        let error = call(&mut window, &mut access, RECTANGLE_CAPABILITY_ID, input)
            .expect_err("no such band");
        assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE, "{band}");
        assert_eq!(error.context.next_steps, [UNKNOWN_BAND_NEXT_STEP], "{band}");
    }
    assert!(window.flow.drawings.items().is_empty());
    assert!(access.events.is_empty(), "nothing journaled");
}

#[test]
fn a_collapsed_indicator_pane_refuses_a_call_as_it_refuses_the_hand() {
    let mut window = FakeWindow::new();
    window.flow.cvd_collapsed = true;
    let mut access = FakeAccess::default();
    let input = quick_range_input(&range_on(Action::Rectangle, cvd()), PaneSide::Flow).unwrap();
    let error = call(&mut window, &mut access, RECTANGLE_CAPABILITY_ID, input)
        .expect_err("a collapsed strip has no axis");
    assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(
        error
            .message
            .contains(quantick_drawings::gesture::COLLAPSED_BAND_REFUSAL),
        "{}",
        error.message
    );
    assert!(window.flow.drawings.items().is_empty());
    assert!(access.events.is_empty());
}

#[test]
fn a_price_only_tool_refuses_an_indicator_band_instead_of_reading_cvd_as_price() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    let input =
        quick_range_input(&range_on(Action::Profile, cvd()), PaneSide::Flow).expect("serializable");
    let error = call_version(
        &mut window,
        &mut access,
        (PROFILE_CAPABILITY_ID, PROFILE_CAPABILITY_VERSION),
        input,
    )
    .expect_err("a volume profile is price");
    assert_eq!(error.code.as_str(), codes::INVALID_REQUEST);
    assert!(window.flow.drawings.items().is_empty());
    assert!(access.events.is_empty());
}

#[test]
fn a_listed_marks_band_is_the_band_a_call_takes() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    let input = quick_range_input(&range_on(Action::TrendLine, cvd()), PaneSide::Flow).unwrap();
    call(&mut window, &mut access, TREND_LINE_CAPABILITY_ID, input).expect("placed");
    // What the drawings snapshot lists for the mark, handed back unchanged.
    let listed = annotation_band(&window.flow.drawings.items()[0].band).expect("a value band");
    let mut again = quick_range_input(
        &range_on(Action::TrendLine, DrawingBand::Price),
        PaneSide::Flow,
    )
    .unwrap();
    again["band"] = serde_json::to_value(&listed).unwrap();
    call(&mut window, &mut access, TREND_LINE_CAPABILITY_ID, again).expect("placed again");
    assert_eq!(window.flow.drawings.items()[1].band, cvd());
    assert_eq!(
        annotation_band(&DrawingBand::AllBands),
        None,
        "time-only: no axis"
    );
}

/// A projection is placed from its two-anchor leg; a legacy three-anchor
/// call still places, origin kept; any other count is refused before
/// anything lands.
#[test]
fn a_projection_call_takes_two_anchors_or_the_legacy_three() {
    let anchor = |time: i64, bar: &str, price: &str| json!({ "time_unix_ms": time, "bar_position": bar, "price": price });
    let leg = [anchor(1_000, "0.5", "100"), anchor(2_000, "1.5", "150")];
    let origin = anchor(3_000, "2.5", "120");
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();

    let placed = call(
        &mut window,
        &mut access,
        FIB_PROJECTION_CAPABILITY_ID,
        json!({ "anchors": leg }),
    )
    .expect("two anchors place a projection");
    assert_eq!(placed["anchors"].as_array().map(Vec::len), Some(2));
    assert_eq!(window.flow.drawings.items()[0].points.len(), 2);

    let legacy = call(
        &mut window,
        &mut access,
        FIB_PROJECTION_CAPABILITY_ID,
        json!({ "anchors": [leg[0], leg[1], origin] }),
    )
    .expect("the legacy three anchors still place");
    assert_eq!(legacy["anchors"].as_array().map(Vec::len), Some(3));
    let kept = &window.flow.drawings.items()[1].points;
    assert_eq!(kept.len(), 3);
    assert!(
        (kept[2].price - 120.0).abs() < f64::EPSILON,
        "origin C kept"
    );

    let too_many = call(
        &mut window,
        &mut access,
        FIB_PROJECTION_CAPABILITY_ID,
        json!({ "anchors": [leg[0], leg[1], origin, origin] }),
    )
    .expect_err("four anchors are no projection");
    assert_eq!(too_many.code.as_str(), codes::INVALID_REQUEST);

    let refused = call(
        &mut window,
        &mut access,
        FIB_RETRACEMENT_CAPABILITY_ID,
        json!({ "anchors": [leg[0], leg[1], origin] }),
    );
    assert!(refused.is_err(), "a retracement never takes three");
    assert_eq!(window.flow.drawings.items().len(), 2, "nothing more placed");
}

/// A Fibonacci call short of its leg is refused and places nothing.
#[test]
fn a_fibonacci_call_with_one_anchor_places_nothing() {
    let anchor = json!({ "time_unix_ms": 1_000, "bar_position": "0.5", "price": "100" });
    let mut window = FakeWindow::new();
    for capability in [FIB_RETRACEMENT_CAPABILITY_ID, FIB_PROJECTION_CAPABILITY_ID] {
        let input = json!({ "anchors": [anchor] });
        let error = call(&mut window, &mut FakeAccess::default(), capability, input)
            .expect_err("one anchor is no leg");
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{capability}");
    }
    assert!(window.flow.drawings.items().is_empty());
}

/// A profile anchor past the last bar answers in chart space, with no time
/// the chart does not have.
#[test]
fn a_profile_anchor_past_the_last_bar_answers_without_a_time() {
    let anchors = json!([
        { "time_unix_ms": 2_000, "bar_position": "1.5", "price": "100" },
        { "bar_position": "12.5", "price": "104.25" }
    ]);
    let mut window = FakeWindow::new();
    let version = (PROFILE_CAPABILITY_ID, PROFILE_CAPABILITY_VERSION);
    let placed = call_version(
        &mut window,
        &mut FakeAccess::default(),
        version,
        json!({ "anchors": anchors }),
    )
    .expect("version 2 takes projected chart space");
    assert_eq!(placed["anchors"][1]["bar_position"], "12.5");
    assert!(placed["anchors"][1].get("time_unix_ms").is_none());
    let points = &window.flow.drawings.items()[0].points;
    assert_eq!(points[1], ChartPoint::at_time(12.5, 104.25, None));
}

#[path = "drawing_text_tests.rs"]
mod drawing_text_tests;

#[test]
fn a_position_plan_answers_the_legs_it_placed() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    let input = json!({
        "anchors": [
            { "time_unix_ms": 1_000, "bar_position": "0.5", "price": "100" },
            { "time_unix_ms": 3_000, "bar_position": "2.5", "price": "95" },
        ],
    });
    let result =
        call(&mut window, &mut access, LONG_POSITION_CAPABILITY_ID, input).expect("placed");
    assert_eq!(
        result["position"],
        json!({ "entry": "100", "stop": "95", "target": "105", "ratio": "1", "measured": "stop" })
    );
    assert_eq!(access.events.len(), 1, "journaled as one object");
    let short = json!({
        "anchors": [
            { "time_unix_ms": 1_000, "bar_position": "0.5", "price": "100" },
            { "time_unix_ms": 3_000, "bar_position": "2.5", "price": "105" },
        ],
    });
    call(
        &mut window,
        &mut access,
        SHORT_POSITION_CAPABILITY_ID,
        short,
    )
    .expect("placed");
    let placed = window.flow.drawings.items();
    assert_eq!(placed.len(), 2, "one drawing per plan");
    assert!(
        placed.iter().all(|plan| plan.author == assistant_author()),
        "each plan is attributed to its caller"
    );
}

#[test]
fn a_flat_position_plan_is_refused_and_places_nothing() {
    let mut window = FakeWindow::new();
    let mut access = FakeAccess::default();
    let input = json!({
        "anchors": [
            { "time_unix_ms": 1_000, "bar_position": "0.5", "price": "100" },
            { "time_unix_ms": 3_000, "bar_position": "2.5", "price": "100" },
        ],
    });
    let error = call(
        &mut window,
        &mut access,
        SHORT_POSITION_CAPABILITY_ID,
        input,
    )
    .expect_err("a plan with no stop or target");
    assert!(
        error.message.contains("stop or target"),
        "{}",
        error.message
    );
    assert!(window.flow.drawings.items().is_empty());
    assert!(access.events.is_empty());
}

/// A call's anchor past the newest bar of a chart that does not cut by time
/// takes the time the hand's would: projected, marked so in the result and
/// the listing, and the drawing can then show on all timeframes.
#[test]
fn a_future_anchor_on_a_tick_chart_is_stamped_projected_and_shares() {
    let mut window = FakeWindow::new();
    window.flow.projected_step = Some(1_000);
    let anchors = json!([
        { "time_unix_ms": 2_000, "bar_position": "1.5", "price": "100" },
        { "bar_position": "4.5", "price": "104" }
    ]);
    let input = json!({ "anchors": anchors });
    let placed = call(
        &mut window,
        &mut FakeAccess::default(),
        RECTANGLE_CAPABILITY_ID,
        input,
    )
    .expect("placed");
    assert_eq!(
        placed["anchors"][1]["time_unix_ms"], 5_000,
        "two slots past"
    );
    assert_eq!(placed["anchors"][1]["time_projected"], true);
    assert!(
        placed["anchors"][0].get("time_projected").is_none(),
        "exact"
    );

    let drawings = &mut window.flow.drawings;
    let mark = &drawings.items()[0];
    assert!(mark.time_projected() && mark.shareable());
    let listed = crate::analysis::drawing_snapshot(drawings, 0);
    assert!(listed.time_projected, "the listing labels it");
    let scope = crate::drawing_scope::DrawingScopeInput {
        tab_id: WireU64::new(7),
        pane_id: WireU64::new(70),
        drawing_id: WireU64::new(mark.id.0),
        scope: crate::drawing_scope::ScopeName::AllCharts,
        all_windows: None,
    };
    let shared = crate::drawing_scope::set_scope(drawings, &scope, "tick:100");
    assert!(shared.expect("a projected time places it").changed);
}

/// A Quick Range end past the newest tick bar keeps its slot and takes the
/// pane's projected time.
#[test]
fn a_profile_range_released_past_the_newest_tick_bar_places_on_that_slot() {
    let mut window = FakeWindow::new();
    window.flow.projected_step = Some(1_000);
    let mut end = ChartPoint::at_time(6.25, 104.0, None);
    window.flow.stamp(&mut end);
    let mut range = range_on(Action::Profile, DrawingBand::Price);
    range.anchors[1] = quantick_chart_interaction::quick_range::Anchor {
        bar: end.bar,
        price: end.price,
        time_ms: end.time_ms,
    };
    let input = quick_range_input(&range, PaneSide::Flow).expect("serializable");
    let version = (PROFILE_CAPABILITY_ID, PROFILE_CAPABILITY_VERSION);
    let placed = call_version(&mut window, &mut FakeAccess::default(), version, input)
        .expect("a future end never blocks");

    assert_eq!(placed["anchors"][1]["bar_position"], "6.25");
    assert_eq!(placed["anchors"][1]["time_projected"], true);
    let points = &window.flow.drawings.items()[0].points;
    assert_eq!(points[1], end, "the released slot, stamped by the pane");
}

/// Every registered drawing tool has one matrix row, in tool id order; each
/// call its row names is docked and has one readback; and no create call is
/// left out of the rows.
#[test]
fn each_drawing_tool_has_one_behaviour_and_each_of_its_calls_one_spec_and_readback() {
    let mut registry = ActionRegistry::<FakeWindow, FakeAccess>::new();
    register(&mut registry).expect("the annotate descriptors are valid");
    let docked: Vec<_> = registry
        .descriptors()
        .map(|call| (call.id.as_str(), call.version))
        .collect();
    let mut tools = Vec::new();
    let mut named = Vec::new();
    for row in TOOL_BEHAVIOURS {
        let [(Source::DrawingTool, tool)] = row.keys else {
            panic!("{} claims one drawing tool", row.id);
        };
        assert_eq!(row.id, format!("tool.{tool}"));
        tools.push(*tool);
        let Mapping::Capabilities(calls) = row.mapping else {
            assert_eq!(*tool, "brush", "only the brush has no call");
            continue;
        };
        for call in calls {
            let readbacks = READBACKS.iter().filter(|row| row.capability == *call);
            assert_eq!(readbacks.count(), 1, "{call} has one readback");
            named.push((*call, CAPABILITY_VERSION));
            if *call == PROFILE_CAPABILITY_ID {
                named.push((*call, PROFILE_CAPABILITY_VERSION));
            }
        }
    }
    let mut registered = quantick_drawings::DRAWING_TOOLS.map(|tool| tool.id());
    registered.sort_unstable();
    assert_eq!(tools, registered);
    named.sort_unstable();
    let creates: Vec<_> = docked
        .into_iter()
        .filter(|(id, _)| id.ends_with(".create"))
        .collect();
    assert_eq!(named, creates);
}
