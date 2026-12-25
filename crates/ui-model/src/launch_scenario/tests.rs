use super::*;
use quantick_control_wire::workspace;
use quantick_workspace::layout_document::LayoutBook;

struct Window {
    layouts: LayoutBook,
    canvas: CanvasLayout,
    ops: Vec<Op>,
}
impl Default for Window {
    fn default() -> Self {
        Self {
            layouts: LayoutBook::starter(vec![]),
            canvas: CanvasLayout::Single,
            ops: vec![],
        }
    }
}
impl Desk for Window {
    fn apply(&mut self, op: Op) {
        if let Op::Layout(layout) = op {
            self.canvas = layout;
        }
        self.ops.push(op);
    }
    fn has_layout(&mut self, name: &str) -> bool {
        self.layouts.by_name(name).is_some()
    }
    fn has_script(&mut self, _: &str) -> bool {
        false
    }
    fn flow_address(&mut self) -> (u64, u64) {
        (13, 72)
    }
    fn workspace_menu(&mut self, _: &str) -> bool {
        true
    }
    fn canvas_layout(&mut self) -> CanvasLayout {
        self.canvas
    }
}

fn captured<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    |name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value).to_owned())
    }
}

#[test]
fn a_layout_tab_switches_to_a_persisted_name_and_creates_a_missing_one() {
    let mut window = Window::default();
    let existing = window.layouts.active().name.clone();
    for (name, id) in [
        (existing.as_str(), workspace::TAB_SWITCH_CAPABILITY_ID),
        ("Scalp", workspace::TAB_CREATE_CAPABILITY_ID),
    ] {
        Scenario(&captured(&[("QUANTICK_LAYOUT_TAB", name)])).layout(&mut window);
        let [Op::Call(call)] = window.ops.as_slice() else {
            panic!("expected a single registered call");
        };
        assert_eq!(call.id, id);
        assert_eq!(call.input["name"], name);
        window.ops.clear();
    }
}

#[test]
fn context_folds_observe_the_layout_selected_earlier_in_the_phase() {
    for (name, upper, lower, expected) in [
        ("time+time+flow", "1", "0", Some(true)),
        ("time+time+flow", "0", "1", Some(false)),
        ("time+time+flow", "1", "1", None),
        ("time+flow", "1", "0", None),
    ] {
        let mut window = Window::default();
        Scenario(&captured(&[
            ("QUANTICK_LAYOUT", name),
            ("QUANTICK_CONTEXT_UPPER_COLLAPSED", upper),
            ("QUANTICK_CONTEXT_LOWER_COLLAPSED", lower),
        ]))
        .after_replay(&mut window);
        let folds: Vec<_> = window
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::FoldContext(upper) => Some(*upper),
                _ => None,
            })
            .collect();
        assert_eq!(folds, expected.into_iter().collect::<Vec<_>>());
    }
}

#[test]
fn restored_history_is_overridden_only_by_valid_inputs_in_launch_order() {
    let mut history = quantick_session::HistorySettings {
        progressive_history: true,
        history_reach: history_reach::HistoryReach::Sessions(2),
        history_reach_span_minutes: 60,
        venue_lead_in: true,
    };
    Scenario(&captured(&[
        ("QUANTICK_HISTORY_REACH_SPAN_MINUTES", "180"),
        ("QUANTICK_HISTORY_REACH", "span"),
        ("QUANTICK_PROGRESSIVE_HISTORY", "0"),
        ("QUANTICK_VENUE_LEAD_IN", "true"),
    ]))
    .history(&mut history);
    assert_eq!(history.history_reach, history_reach::HistoryReach::Hours(3));
    assert!(history.venue_lead_in);
    assert!(!history.progressive_history);
    let restored = history;
    Scenario(&captured(&[
        ("QUANTICK_HISTORY_REACH_SPAN_MINUTES", "-1"),
        ("QUANTICK_HISTORY_REACH", "typo"),
        ("QUANTICK_PROGRESSIVE_HISTORY", "on"),
    ]))
    .history(&mut history);
    assert_eq!(history, restored);
}

#[test]
fn a_launch_without_hooks_stages_nothing_and_the_footprint_is_a_layer_call() {
    let mut window = Window::default();
    Scenario(&captured(&[])).before_seed(&mut window, false, None);
    Scenario(&captured(&[])).after_replay(&mut window);
    assert!(window.ops.is_empty());
    Scenario(&captured(&[])).before_seed(&mut window, true, None);
    let [Op::Call(call)] = window.ops.as_slice() else {
        panic!("expected a single registered call");
    };
    assert_eq!(
        *call,
        layers::layer_call((13, 72), ChartLayer::Footprint, true)
    );
}

#[test]
fn listed_calls_run_in_order_between_the_layout_and_the_chart_menu() {
    let list = r#"[{"id": "layout.pane.collapse"}, {"id": "desk.save"}]"#;
    let mut window = Window::default();
    Scenario(&captured(&[
        ("QUANTICK_LAYOUT", "time+time+flow"),
        ("QUANTICK_CONTEXT_UPPER_COLLAPSED", "1"),
        ("QUANTICK_CALLS", list),
        ("QUANTICK_PANE_MENU", "1"),
        ("QUANTICK_WORKSPACE_EXPORT", "out.toml"),
    ]))
    .after_replay(&mut window);
    let [
        Op::Layout(_),
        Op::FoldContext(true),
        Op::Call(first),
        Op::Call(second),
        Op::PaneMenu(_),
        Op::Export(_),
    ] = window.ops.as_slice()
    else {
        panic!("the calls run after the folds and before the menu");
    };
    assert_eq!((first.id, second.id), ("layout.pane.collapse", "desk.save"));
}

#[test]
fn a_list_that_cannot_be_read_runs_none_of_its_calls() {
    let mut window = Window::default();
    let list = r#"[{"id": "desk.save"}, {"input": {}}]"#;
    Scenario(&captured(&[("QUANTICK_CALLS", list)])).after_replay(&mut window);
    assert!(window.ops.is_empty());
}
