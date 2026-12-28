use super::*;
use quantick_alerts::TargetKind;
use quantick_control_wire::alerts::TargetResolveError;

fn key(asset: &str) -> DrawingKey {
    DrawingKey::of_pane("fixture", asset.to_owned(), None)
}

/// An identity issued for drawing `id` under `key`, as the store issues it.
fn identity(key: &DrawingKey, id: u64) -> DurableDrawingRef {
    drawing_identity::issue("workspace", key, id, "entropy").unwrap()
}

fn pane(tab_index: usize, pane_id: u64, key: Option<DrawingKey>, focused: bool) -> ShownPane {
    ShownPane {
        tab_index,
        pane_id,
        key,
        focused,
        drawings: vec![],
    }
}

fn shown(index: usize, identity: Option<DurableDrawingRef>) -> ShownDrawing {
    ShownDrawing {
        index,
        identity,
        all_timeframes: false,
    }
}

fn copy(tab_index: usize, pane_id: u64, index: usize) -> Located {
    Located::Found(DrawingCopy {
        tab_index,
        pane_id,
        index,
    })
}

/// A window that records what it was asked to do.
struct FakeHost {
    panes: Vec<ShownPane>,
    resolved: Result<DurableDrawingRef, TargetResolveError>,
    revealed: usize,
    selected: Vec<DrawingCopy>,
    notes: Vec<String>,
}

impl FakeHost {
    fn new() -> Self {
        Self {
            panes: vec![],
            resolved: Err(TargetResolveError::Missing),
            revealed: 0,
            selected: vec![],
            notes: vec![],
        }
    }
}

impl RequestHost for FakeHost {
    fn alert_resolve_target(
        &mut self,
        _: DrawingSelector,
    ) -> Result<DurableDrawingRef, TargetResolveError> {
        self.resolved.clone()
    }
    fn reveal_dock(&mut self) {
        self.revealed += 1;
    }
    fn shown_panes(&self) -> Vec<ShownPane> {
        self.panes.clone()
    }
    fn select_copy(&mut self, copy: DrawingCopy) {
        self.selected.push(copy);
    }
    fn note(&mut self, message: String) {
        self.notes.push(message);
    }
    fn held_drawings(&mut self) -> Vec<DurableDrawingRef> {
        let shown = self.panes.iter().flat_map(|pane| &pane.drawings);
        shown
            .filter_map(|drawing| drawing.identity.clone())
            .collect()
    }
}

/// Saved alerts, one per list of watched drawings, as the book answers them.
fn saved(watched: &[&[&DurableDrawingRef]]) -> Vec<AlertView> {
    let mut book = quantick_alerts::AlertBook::default();
    let draft = crate::alerts::tests::opened_draft();
    for targets in watched {
        let mut spec = draft.draft().unwrap().spec.clone();
        spec.conditions = targets
            .iter()
            .map(|target| quantick_alerts::Predicate {
                operator: quantick_alerts::Operator::Crossing,
                target: quantick_alerts::TargetRef::Drawing((*target).clone()),
            })
            .collect();
        book.command(quantick_alerts::AlertCommand::Create(spec), 0)
            .expect("a valid alert");
    }
    book.views().unwrap()
}

const SELECTOR: DrawingSelector = DrawingSelector {
    tab_id: 1,
    pane_id: 2,
    drawing_id: 3,
};

#[test]
fn locate_finds_the_one_shown_copy() {
    let key = key("A");
    let target = identity(&key, 3);
    let mut other = pane(0, 7, Some(key.clone()), false);
    other.drawings = vec![shown(0, None), shown(1, Some(identity(&key, 4)))];
    let mut holder = pane(1, 9, Some(key.clone()), false);
    holder.drawings = vec![shown(0, None), shown(2, Some(target.clone()))];
    assert_eq!(locate(&target, &[other, holder]), copy(1, 9, 2));
}

#[test]
fn locate_reports_a_target_no_pane_shows() {
    let key = key("A");
    let mut holder = pane(0, 7, Some(key.clone()), true);
    holder.drawings = vec![shown(0, Some(identity(&key, 4)))];
    assert_eq!(locate(&identity(&key, 3), &[holder]), Located::Missing);
    assert_eq!(locate(&identity(&key, 3), &[]), Located::Missing);
}

#[test]
fn a_known_mirror_is_not_ambiguous_and_the_focused_copy_wins() {
    let key = key("A");
    let target = identity(&key, 3);
    let mut first = pane(0, 7, Some(key.clone()), false);
    first.drawings = vec![shown(4, Some(target.clone()))];
    let mut focused = pane(1, 9, Some(key.clone()), true);
    focused.drawings = vec![shown(5, Some(target.clone()))];
    assert_eq!(
        locate(&target, &[first.clone(), focused.clone()]),
        copy(1, 9, 5)
    );
    // With nothing focused the first shown copy wins.
    focused.focused = false;
    assert_eq!(locate(&target, &[first, focused]), copy(0, 7, 4));
}

#[test]
fn an_all_timeframes_copy_belongs_under_its_market_key() {
    let pane_key = key("A").in_scope(quantick_workspace::market_settings::DrawingScope {
        workspace: 17,
        layout: quantick_workspace::layout_document::LayoutId(5),
    });
    let target = identity(&pane_key.all_timeframes_key(), 3);
    let mut holder = pane(0, 7, Some(pane_key), true);
    holder.drawings = vec![ShownDrawing {
        index: 1,
        identity: Some(target.clone()),
        all_timeframes: true,
    }];
    assert_eq!(locate(&target, &[holder.clone()]), copy(0, 7, 1));
    holder.drawings[0].all_timeframes = false;
    assert_eq!(locate(&target, &[holder]), Located::Ambiguous);
}

#[test]
fn a_copy_outside_its_key_or_twice_in_a_pane_is_ambiguous() {
    let key_a = key("A");
    let target = identity(&key_a, 3);
    let mut foreign = pane(0, 7, Some(key("B")), true);
    foreign.drawings = vec![shown(0, Some(target.clone()))];
    assert_eq!(locate(&target, &[foreign]), Located::Ambiguous);
    let mut keyless = pane(0, 7, None, true);
    keyless.drawings = vec![shown(0, Some(target.clone()))];
    assert_eq!(locate(&target, &[keyless]), Located::Ambiguous);
    let mut twice = pane(0, 7, Some(key_a), true);
    twice.drawings = vec![
        shown(0, Some(target.clone())),
        shown(1, Some(target.clone())),
    ];
    assert_eq!(locate(&target, &[twice]), Located::Ambiguous);
}

#[test]
fn apply_selects_the_located_copy_or_notes_why_not() {
    let key = key("A");
    let target = identity(&key, 3);
    let mut host = FakeHost::new();
    let mut state = State::default();
    let locate_request = || Request {
        locate: Some(target.clone()),
        ..Request::default()
    };
    apply(&mut state, &mut host, locate_request());
    assert_eq!(host.notes, [MISSING]);
    let mut holder = pane(0, 7, Some(key.clone()), true);
    holder.drawings = vec![shown(2, Some(target.clone()))];
    host.panes = vec![holder.clone()];
    apply(&mut state, &mut host, locate_request());
    assert_eq!(
        host.selected,
        [DrawingCopy {
            tab_index: 0,
            pane_id: 7,
            index: 2,
        }]
    );
    holder.drawings.push(shown(3, Some(target.clone())));
    host.panes = vec![holder];
    apply(&mut state, &mut host, locate_request());
    assert_eq!(host.notes, [MISSING, AMBIGUOUS]);
    assert_eq!(host.selected.len(), 1);
    assert_eq!(
        state.error(),
        None,
        "the model never sees a host-owned locate"
    );
    assert_eq!(host.revealed, 0);
}

#[test]
fn apply_opens_the_dock_and_the_manager() {
    let mut host = FakeHost::new();
    let mut state = State::default();
    apply(
        &mut state,
        &mut host,
        Request {
            open: true,
            ..Request::default()
        },
    );
    assert_eq!(host.revealed, 1);
    assert!(state.is_open());
}

#[test]
fn apply_settles_a_resolve_on_the_waiting_condition() {
    let target = identity(&key("A"), 3);
    let mut host = FakeHost::new();
    let mut state = State::default();
    let mut chart = super::super::tests::context();
    chart.drawings.push(super::super::DrawingChoice {
        selector: SELECTOR,
        target: None,
        kind: TargetKind::Rectangle,
        name: "Region fixture".into(),
    });
    Model::update(
        &mut state,
        Intent::Create {
            context: Box::new(chart),
            target: None,
        },
    );
    Model::update(
        &mut state,
        Intent::Resolve {
            index: 0,
            selector: SELECTOR,
        },
    );
    host.resolved = Ok(target.clone());
    apply(
        &mut state,
        &mut host,
        Request {
            resolve: Some(SELECTOR),
            ..Request::default()
        },
    );
    assert_eq!(
        state.draft().unwrap().spec.conditions[0].target,
        quantick_alerts::TargetRef::Drawing(target)
    );
    assert_eq!(state.error(), None);
}

#[test]
fn open_drawing_opens_the_editor_or_notes_the_refusal() {
    let mut host = FakeHost::new();
    let mut state = State::default();
    open_drawing(&mut state, &mut host, SELECTOR, Vec::new());
    assert_eq!(host.notes, ["Alert target unavailable: Missing"]);
    assert!(!state.has_pending_drawing());
    host.resolved = Ok(identity(&key("A"), 3));
    open_drawing(&mut state, &mut host, SELECTOR, Vec::new());
    assert!(state.is_open());
    assert!(state.has_pending_drawing());
    assert_eq!(host.notes.len(), 1);
}

/// Only a drawing an alert can watch is offered, named as the lists name it
/// and addressed by its tab, pane and drawing id.
#[test]
fn of_drawings_offers_only_targetable_drawings() {
    use quantick_drawings::{ChartPoint, DRAWING_TOOLS, DrawingBand, Drawings, RECTANGLE_TOOL_ID};
    let tool = |pick: fn(&quantick_drawings::DrawingTool) -> bool| {
        DRAWING_TOOLS
            .into_iter()
            .find(pick)
            .expect("a registered tool")
    };
    let mut drawings = Drawings::default();
    let note = tool(|tool| tool.holds_text());
    drawings.place_on(
        note,
        &DrawingBand::Price,
        ChartPoint::at_time(1.0, 10.0, None),
    );
    let rectangle = tool(|tool| tool.id() == RECTANGLE_TOOL_ID);
    drawings.place(rectangle, ChartPoint::at_time(0.0, 100.0, None));
    drawings.place(rectangle, ChartPoint::at_time(30.0, 110.0, None));
    let placed = &drawings.items()[1];
    let choices = super::super::DrawingChoice::of_drawings(&drawings, 4, 9);
    let expected = super::super::DrawingChoice {
        selector: DrawingSelector {
            tab_id: 4,
            pane_id: 9,
            drawing_id: placed.id.0,
        },
        target: placed.durable_identity.clone(),
        kind: TargetKind::Rectangle,
        name: placed.display_label(1),
    };
    assert_eq!(choices, vec![expected], "the note is skipped");
}

/// The clock opens a new alert, the only one, or the list, by how many the
/// drawing has.
#[test]
fn the_clock_opens_by_how_many_alerts_the_drawing_has() {
    let key = key("A");
    let (target, other) = (identity(&key, 3), identity(&key, 4));
    let (one, two): (&[&DurableDrawingRef], _) = (&[&target], [&target, &other]);
    for (row, alerts, name, listed, revealed) in [
        (
            "none",
            saved(&[&[&other]]),
            Some("TEST price alert"),
            false,
            0,
        ),
        (
            "one",
            saved(&[one, &[&other]]),
            Some("TEST price alert"),
            false,
            0,
        ),
        ("several", saved(&[one, &two]), None, true, 1),
    ] {
        let mut host = FakeHost::new();
        host.resolved = Ok(target.clone());
        let mut state = State::default();
        open_drawing(&mut state, &mut host, SELECTOR, alerts);
        let context = crate::alerts::tests::context();
        Model::update(&mut state, Intent::ConsumePending(Some(Box::new(context))));
        let draft = state.draft();
        assert_eq!(draft.map(|draft| draft.spec.name.as_str()), name, "{row}");
        let saved_alert = draft.is_some_and(|draft| draft.revision.is_some());
        assert_eq!(saved_alert, row == "one", "{row}");
        assert_eq!(state.lists_one_drawing(), listed, "{row}");
        assert_eq!(host.revealed, revealed, "{row}");
    }
}

/// A delete takes the alerts on what went, multi-condition ones too, and
/// spares a drawing another pane still holds.
#[test]
fn a_delete_takes_only_the_alerts_of_drawings_no_pane_holds() {
    let key = key("A");
    let (gone, held) = (identity(&key, 3), identity(&key, 4));
    let alerts = saved(&[&[&gone], &[&held], &[&held, &gone]]);
    let ids: Vec<_> = alerts.iter().map(|view| (view.spec.id, 1)).collect();
    let mut host = FakeHost::new();
    let mut holder = pane(0, 7, Some(key.clone()), true);
    holder.drawings = vec![shown(0, Some(held.clone()))];
    host.panes = vec![holder];
    let deleted = [gone, held];
    assert_eq!(orphaned(&mut host, &alerts, &deleted), [ids[0], ids[2]]);
    assert_eq!(orphaned(&mut host, &alerts, &deleted[1..]), []);
    assert_eq!(
        removed_note(1),
        "1 alert removed with the drawing; Undo does not restore it."
    );
    assert_eq!(
        removed_note(2),
        "2 alerts removed with the drawing; Undo does not restore them."
    );
}
