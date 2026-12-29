#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use super::*;
use crate::test_support::{FakeAccess, FakeWindow};
use quantick_control::error::codes;
use quantick_control_host::authority::COCKPIT_LAYOUT_PERMISSION_ID;
use quantick_engine::bar_registry::definitions::TICK;
use serde_json::{Value, json};

/// Resizing a context pair is a layout call: the cockpit scope alone
/// does not reach it.
#[test]
fn resizing_a_pair_needs_the_layout_scope() {
    assert!(
        RESIZE_PAIR
            .spec
            .permissions
            .contains(&COCKPIT_LAYOUT_PERMISSION_ID)
    );
}

/// One tab (id 1) of three panes, the flow pane at address 0, as the layout
/// calls read and change it.
struct FakeCanvas {
    width: f32,
    fraction: f32,
    collapsed: bool,
    flow_collapsed: bool,
    /// Whether the context column has anything to fold.
    foldable: bool,
    flow_rail: bool,
    hidden: Vec<PaneSide>,
    focus: PaneSide,
    /// The bars every context chart shares here.
    bars: SpecSelector,
}

struct FakeLayout {
    tab: FakeCanvas,
    book: LayoutBook,
    strip_opens: bool,
}

impl FakeLayout {
    /// A drawn tab whose column and flow pane both fold.
    fn drawn() -> Self {
        Self {
            tab: FakeCanvas {
                width: 1_000.0,
                fraction: 0.5,
                collapsed: false,
                flow_collapsed: false,
                foldable: true,
                flow_rail: true,
                hidden: Vec::new(),
                focus: PaneSide::Flow,
                bars: SpecSelector::new(TICK.of(1)),
            },
            book: LayoutBook::default(),
            strip_opens: true,
        }
    }
}

impl LayoutTab for FakeCanvas {
    fn reading(&self) -> CanvasReading {
        CanvasReading {
            preset_id: "time+time+flow",
            pane_count: 3,
            focused_pane: self.focus.index(),
            fraction: self.fraction,
            collapsed: self.collapsed,
            flow_collapsed: self.flow_collapsed,
        }
    }
    fn has_pane(&self, pane: usize) -> bool {
        pane < 3
    }
    fn focused_side(&self) -> PaneSide {
        self.focus
    }
    fn last_canvas_width(&self) -> f32 {
        self.width
    }
    fn pick_preset(&mut self, _: &'static LayoutPreset) -> bool {
        true
    }
    fn set_split_fraction(&mut self, fraction: f32) -> bool {
        std::mem::replace(&mut self.fraction, fraction) != fraction
    }
    fn set_context_collapsed(&mut self, collapsed: bool) -> bool {
        self.foldable && std::mem::replace(&mut self.collapsed, collapsed) != collapsed
    }
    fn flow_has_rail(&self) -> bool {
        self.flow_rail
    }
    fn set_flow_collapsed(&mut self, collapsed: bool) -> bool {
        std::mem::replace(&mut self.flow_collapsed, collapsed) != collapsed
    }
    fn shows(&self, side: PaneSide) -> bool {
        !self.hidden.contains(&side)
    }
    fn focus(&mut self, side: PaneSide) -> bool {
        std::mem::replace(&mut self.focus, side) != side
    }
    fn bars_mut(&mut self, pane: usize) -> Option<&mut SpecSelector> {
        (pane > 0).then_some(&mut self.bars)
    }
    fn set_pane_bar_spec(&mut self, _: usize, _: BarConfiguration) -> Result<bool, OwnerFault> {
        Ok(false)
    }
    fn resize_context_pair(
        &mut self,
        _: u64,
        _: (u64, u64),
        _: f32,
        _: ActorKind,
    ) -> Option<Result<(f32, bool), OwnerFault>> {
        None
    }
}

/// The fake, lent for one call.
struct Lent<'a>(&'a mut FakeLayout);

crate::test_support::fake_tab_directory!(Lent<'_>, |_host| [1]);

impl LayoutOwner for Lent<'_> {
    fn layout_book(&self) -> &LayoutBook {
        &self.0.book
    }
    fn focused_pane_layout(&self) -> LayoutId {
        self.0.book.active().id
    }
    fn shown_count(&self, _: LayoutId) -> usize {
        0
    }
    fn switch_pane_layout(
        &mut self,
        _: u64,
        _: PaneSide,
        _: LayoutId,
    ) -> Result<bool, LayoutError> {
        Ok(false)
    }
    fn create_layout(&mut self, _: Option<&str>) -> Result<LayoutId, LayoutError> {
        unreachable!("no test here creates a layout")
    }
    fn rename_layout(&mut self, _: LayoutId, _: &str) -> Result<bool, LayoutError> {
        unreachable!("no test here renames a layout")
    }
    fn open_layout_strip(&mut self) -> bool {
        self.0.strip_opens
    }
    fn move_context_pane(&mut self, _: u64, from: usize, to: usize) -> bool {
        from != to
    }
    fn layout_tab(&mut self, index: usize) -> Option<&mut dyn LayoutTab> {
        (index == 0).then_some(&mut self.0.tab as &mut dyn LayoutTab)
    }
}

impl Lend<Layouts> for FakeLayout {
    fn lend(&mut self) -> Box<dyn LayoutOwner + '_> {
        Box::new(Lent(self))
    }
}

/// Run `capability` at `version` as the registry docks it.
fn call(
    layout: &mut FakeLayout,
    capability: &str,
    version: u32,
    input: Value,
) -> Result<Value, ControlError> {
    let mut registry = ActionRegistry::new();
    register(&mut registry).unwrap();
    let action = (registry.lookup(capability, version))
        .unwrap_or_else(|| panic!("{capability} v{version} docks"));
    (action.handler)(
        layout,
        &mut FakeAccess::with_budget(0),
        &FakeWindow::assistant(),
        &input,
    )
}

/// Version 2 answers the share it stored, written exactly, and refuses a
/// share it could not store as sent rather than clamping or rounding it; a
/// tab not drawn yet has no floor to hold a share to, so it refuses any.
#[test]
fn a_v2_resize_answers_the_share_it_stored_and_refuses_one_it_cannot() {
    let mut layout = FakeLayout::drawn();
    let answer = call(
        &mut layout,
        RESIZE_CAPABILITY_ID,
        v2::VERSION,
        json!({ "fraction": "0.4" }),
    )
    .unwrap();
    assert_eq!(answer["fraction"], "0.4", "the share sent, exactly");
    assert_eq!(layout.tab.fraction, 0.4);

    for (fraction, width, refusal) in [
        ("0.1234567", 1_000.0, "decimal places"),
        ("1.5", 1_000.0, "between 0 and 1"),
        ("-0.2", 1_000.0, "between 0 and 1"),
        ("0.3", 0.0, "not been drawn"),
    ] {
        layout.tab.width = width;
        let input = json!({ "fraction": fraction });
        let error = call(&mut layout, RESIZE_CAPABILITY_ID, v2::VERSION, input).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{fraction}");
        assert!(
            error.message.contains(refusal),
            "{fraction}: {}",
            error.message
        );
        assert_eq!(
            layout.tab.fraction, 0.4,
            "{fraction}: the share is untouched"
        );
    }
}

/// Every call that answers the arrangement answers its share as a decimal
/// string at version 2, and version 1 stays registered beside it.
#[test]
fn every_v2_layout_call_answers_the_share_as_a_decimal_string() {
    for (capability, input) in [
        (
            APPLY_PRESET_CAPABILITY_ID,
            json!({ "preset_id": "stack2+flow" }),
        ),
        (FOCUS_CAPABILITY_ID, json!({ "pane": "1" })),
        (MOVE_PANE_CAPABILITY_ID, json!({ "from": "1", "to": "2" })),
        (COLLAPSE_CAPABILITY_ID, json!({})),
        (EXPAND_CAPABILITY_ID, json!({})),
        (FLOW_COLLAPSE_CAPABILITY_ID, json!({})),
        (FLOW_EXPAND_CAPABILITY_ID, json!({})),
        (
            INTERVAL_CAPABILITY_ID,
            json!({ "pane": "1", "interval_ms": 300_000 }),
        ),
    ] {
        let mut layout = FakeLayout::drawn();
        let answer = call(&mut layout, capability, v2::VERSION, input.clone())
            .unwrap_or_else(|error| panic!("{capability}: {error:?}"));
        assert_eq!(answer["fraction"], "0.5", "{capability}: {answer}");
        let v1 = call(&mut layout, capability, 1, input);
        assert!(v1.is_ok(), "{capability} v1 still dispatches: {v1:?}");
    }
}

/// Focus on a pane that is not drawn is refused, never reported as a change
/// the tab's focus would then contradict; a drawn pane takes it.
#[test]
fn focus_refuses_a_hidden_pane_and_takes_a_drawn_one() {
    let mut layout = FakeLayout::drawn();
    layout.tab.hidden.push(PaneSide::Flow);
    layout.tab.focus = PaneSide::Time(0);
    let hidden = call(&mut layout, FOCUS_CAPABILITY_ID, 1, json!({ "pane": "0" })).unwrap_err();
    assert_eq!(hidden.code.as_str(), codes::INVALID_REQUEST);
    assert!(
        hidden.message.contains("not on screen"),
        "{}",
        hidden.message
    );
    assert_eq!(layout.tab.focus, PaneSide::Time(0), "focus did not move");

    let missing = call(&mut layout, FOCUS_CAPABILITY_ID, 1, json!({ "pane": "5" })).unwrap_err();
    assert!(missing.message.contains("no pane"), "{}", missing.message);

    let drawn = call(&mut layout, FOCUS_CAPABILITY_ID, 1, json!({ "pane": "2" })).unwrap();
    assert_eq!(drawn["changed"], true);
    assert_eq!(layout.tab.focus, PaneSide::Time(1));
}

/// With nothing to fold, the context column's calls answer `changed: false`
/// and the flow pane's refuse as a bad request with no refusal code.
#[test]
fn a_fold_with_nothing_to_fold_answers_unchanged_or_refuses() {
    let mut layout = FakeLayout::drawn();
    layout.tab.foldable = false;
    layout.tab.flow_rail = false;
    for capability in [COLLAPSE_CAPABILITY_ID, EXPAND_CAPABILITY_ID] {
        let answer = call(&mut layout, capability, v2::VERSION, json!({})).unwrap();
        assert_eq!(answer["changed"], false, "{capability}");
        assert_eq!(answer["collapsed"], false, "{capability}");
    }
    for capability in [FLOW_COLLAPSE_CAPABILITY_ID, FLOW_EXPAND_CAPABILITY_ID] {
        let error = call(&mut layout, capability, v2::VERSION, json!({})).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{capability}");
        assert_eq!(
            error.message,
            "the flow pane has no right rail in this layout"
        );
        assert_eq!(error.context.details, None, "{capability}: no refusal code");
    }
}

/// The strip's snapshot counts what the focused pane shows through the owner,
/// lights the layout it is told to, and counts none of its own.
#[test]
fn the_snapshot_counts_what_the_owner_says_each_layout_shows() {
    let book = LayoutBook::starter(Vec::new());
    let first = book.active_id();
    let rows = layout_tabs(&book, first, |layout| usize::from(layout == first) * 3);
    let row = rows.iter().find(|row| row.layout_id.get() == first.0);
    let row = row.expect("the active layout's row");
    assert!(row.active);
    assert_eq!(row.indicator_count.get(), 3);
}

/// A preset the registry names is picked; one it does not is refused by name,
/// whichever door asked: the toolbar, a menu row, a shortcut or an agent.
#[test]
fn a_known_preset_is_picked_and_an_unknown_one_refused_by_name() {
    let mut layout = FakeLayout::drawn();
    let known = json!({ "preset_id": "stack2+flow" });
    let answer = call(&mut layout, APPLY_PRESET_CAPABILITY_ID, 1, known).unwrap();
    assert_eq!(answer["changed"], true, "{answer}");
    let unknown = json!({ "preset_id": "no_such_preset" });
    let error = call(&mut layout, APPLY_PRESET_CAPABILITY_ID, 1, unknown).unwrap_err();
    assert!(error.message.contains("no_such_preset"), "{error:?}");
}

/// The strip's call answers which chart it lies over and what it lists, and
/// says why when it may not open.
#[test]
fn opening_the_layout_strip_answers_its_layouts_or_says_why_not() {
    let mut layout = FakeLayout::drawn();
    let answer = call(&mut layout, OPEN_STRIP_CAPABILITY_ID, 1, json!({})).unwrap();
    assert_eq!(
        (&answer["tab_id"], &answer["pane"]),
        (&json!("1"), &json!("0"))
    );
    let listed = answer["layouts"].as_array().unwrap();
    assert_eq!(listed.len(), layout.book.layouts().len());

    layout.strip_opens = false;
    let refused = call(&mut layout, OPEN_STRIP_CAPABILITY_ID, 1, json!({})).unwrap_err();
    assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST);
    assert!(
        refused.message.contains("no layout button"),
        "{}",
        refused.message
    );
}

/// The menu's row and Ctrl+0 fold by hand: only an agent's fold joins a replay's trace.
#[test]
fn a_context_fold_by_hand_stays_off_a_replays_trace() {
    use quantick_control_host::actions::ReplayTrace;
    for spec in [
        <Fold<false, false> as Call<FakeLayout>>::SPEC,
        <Fold<false, true> as Call<FakeLayout>>::SPEC,
    ] {
        assert_eq!(spec.replay, ReplayTrace::AgentsOnly, "{}", spec.spec.id);
    }
}
