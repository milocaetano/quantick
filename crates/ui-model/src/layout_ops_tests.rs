use super::*;
use quantick_workspace::indicator_document::SavedKind;
use quantick_workspace::layout_document::LayoutBook;
use std::path::PathBuf;

#[path = "layout_ops_alert_tests.rs"]
mod alert;

const A: PaneAt = (1, PaneSide::Flow);
const B: PaneAt = (1, PaneSide::Time(0));
const C: PaneAt = (2, PaneSide::Flow);

/// What the host was asked to do, in order.
#[derive(Debug, Clone, PartialEq)]
enum Call {
    Detach(PaneAt),
    /// The pane and the kinds of the set put on it.
    Materialize(PaneAt, Vec<String>),
    Show(PaneAt, usize),
    BringOut(PaneAt),
    Follow,
    Persist,
}

struct FakePane {
    at: PaneAt,
    id: u64,
    layout: PaneLayout,
    facts: PaneFacts,
    drawings: Drawings<DrawingTool>,
    /// What [`LayoutPanes::drawing_key`] answers for it.
    key: Option<DrawingKey>,
}

struct Desk {
    panes: Vec<FakePane>,
    store: LayoutStore,
    focused: PaneAt,
    calls: Vec<Call>,
}

fn indicator(kind: &str) -> SavedIndicator {
    SavedIndicator {
        kind: SavedKind::native(kind),
        hidden: false,
        mouse_vertical_line: false,
        inputs: Vec::new(),
        plot_styles: Vec::new(),
    }
}

impl Desk {
    /// Unseeded panes at `at`, ids 10, 20, ...; "Layout 1" holds a VWAP.
    fn new(at: &[PaneAt]) -> Self {
        let book = LayoutBook::starter(vec![indicator("vwap")]);
        let store = LayoutStore::new(book, PathBuf::from("unused"), true);
        let focused = at[0];
        let mut desk = Self {
            panes: Vec::new(),
            store,
            focused,
            calls: Vec::new(),
        };
        at.iter().zip(1..).for_each(|(&at, n)| desk.add(at, n * 10));
        desk
    }

    /// One more unseeded pane, built after the others.
    fn add(&mut self, at: PaneAt, id: u64) {
        let (layout, facts) = (PaneLayout::default(), PaneFacts::default());
        self.panes.push(FakePane {
            at,
            id,
            layout,
            facts,
            drawings: Drawings::default(),
            key: None,
        });
    }

    fn ops(&mut self) -> LayoutOps<'_, Self> {
        LayoutOps {
            panes: self,
            now: Instant::now(),
        }
    }

    /// Every pane seeded, then a second layout holding an EMA; the log cleared.
    fn seeded_with_second(at: &[PaneAt]) -> (Self, LayoutId, LayoutId) {
        let mut desk = Self::new(at);
        desk.ops().seed_new();
        let first = desk.store.book().active_id();
        let second = desk
            .store
            .session_mut()
            .create(Some("Second"))
            .expect("created");
        let indicators = desk
            .store
            .session_mut()
            .indicators_mut(second)
            .expect("second");
        indicators.push(indicator("ema"));
        desk.calls.clear();
        (desk, first, second)
    }

    fn pane(&self, at: PaneAt) -> &FakePane {
        self.panes.iter().find(|pane| pane.at == at).expect("pane")
    }

    fn pane_mut(&mut self, at: PaneAt) -> &mut FakePane {
        let pane = self.panes.iter_mut().find(|pane| pane.at == at);
        pane.expect("pane")
    }

    fn shows(&self, at: PaneAt) -> Option<LayoutId> {
        let session = self.store.session();
        let view = &self.pane(at).layout.view;
        view.layout().map(|id| session.strip_layout_of(Some(id)))
    }

    fn label(&self, at: PaneAt) -> &str {
        &self.pane(at).layout.label
    }
}

impl LayoutPanes for Desk {
    type Bars = ();
    fn layout_store(&self) -> &LayoutStore {
        &self.store
    }
    fn layout_store_mut(&mut self) -> &mut LayoutStore {
        &mut self.store
    }
    fn layout_targets(&self) -> impl Iterator<Item = PaneAt> + '_ {
        self.panes.iter().map(|pane| pane.at)
    }
    fn layout_pane(&self, at: PaneAt) -> Option<LayoutPaneRead<'_, ()>> {
        let pane = self.panes.iter().find(|pane| pane.at == at)?;
        let (id, layout, facts) = (pane.id, &pane.layout, pane.facts);
        let drawings = &pane.drawings;
        Some(LayoutPaneRead {
            id,
            layout,
            facts,
            drawings,
        })
    }
    fn layout_mut(&mut self, at: PaneAt) -> Option<&mut PaneLayout> {
        let pane = self.panes.iter_mut().find(|pane| pane.at == at)?;
        Some(&mut pane.layout)
    }
    fn store_and_ids(&mut self) -> (&mut LayoutStore, impl Iterator<Item = (u64, u64)> + '_) {
        let ids = self.panes.iter().map(|pane| (pane.at.0, pane.id));
        (&mut self.store, ids)
    }
    fn focused_at(&self) -> PaneAt {
        self.focused
    }
    fn hold_workspaces(&mut self) {}
    fn detach_indicators(&mut self, at: PaneAt) {
        self.calls.push(Call::Detach(at));
    }
    fn materialize(&mut self, at: PaneAt, set: &[SavedIndicator]) {
        let kinds = set
            .iter()
            .map(|saved| format!("{:?}", saved.kind))
            .collect();
        self.calls.push(Call::Materialize(at, kinds));
    }
    fn show(&mut self, at: PaneAt, set: &[SavedIndicator]) {
        self.calls.push(Call::Show(at, set.len()));
    }
    fn bring_out_drawings(&mut self, at: PaneAt, _now: Instant) {
        self.calls.push(Call::BringOut(at));
    }
    fn follow_market_changes(&mut self, _now: Instant) {
        self.calls.push(Call::Follow);
    }
    fn drawing_key(&self, at: PaneAt) -> Option<DrawingKey> {
        self.pane(at).key.clone()
    }
    fn drawings_mut(&mut self, at: PaneAt) -> Option<&mut Drawings<DrawingTool>> {
        let pane = self.panes.iter_mut().find(|pane| pane.at == at)?;
        Some(&mut pane.drawings)
    }
    fn persist_changed_drawings(&mut self, _now: Instant) {
        self.calls.push(Call::Persist);
    }
}

fn kinds(set: &[&str]) -> Vec<String> {
    set.iter()
        .map(|kind| format!("{:?}", SavedKind::native(kind)))
        .collect()
}

#[test]
fn seeding_puts_the_default_set_and_drawings_on_each_new_pane_once() {
    let mut desk = Desk::new(&[A, B]);
    desk.ops().seed_new();
    let first = desk.store.book().active_id();
    let expected = [A, B]
        .into_iter()
        .flat_map(|at| [Call::Materialize(at, kinds(&["vwap"])), Call::BringOut(at)]);
    assert_eq!(
        desk.calls,
        expected.collect::<Vec<_>>(),
        "each pane in order"
    );
    for at in [A, B] {
        assert_eq!(desk.shows(at), Some(first), "{at:?} on the default");
        assert_eq!(desk.label(at), "Layout 1", "{at:?} labelled");
    }
    desk.calls.clear();
    desk.ops().seed_new();
    assert!(desk.calls.is_empty(), "a seeded pane is not seeded again");
}

#[test]
fn seeding_honours_the_layout_a_pane_was_told_to_open_on() {
    let (mut desk, _, second) = Desk::seeded_with_second(&[A]);
    desk.add(C, 99);
    desk.layout_mut(C).expect("C").request_opening(Some(second));
    desk.ops().seed_new();
    assert_eq!(desk.shows(C), Some(second), "the named layout");
    assert_eq!(desk.label(C), "Second");
    assert_eq!(desk.calls[0], Call::Materialize(C, kinds(&["ema"])));
}

#[test]
fn switching_detaches_then_materializes_and_moves_the_default() {
    let (mut desk, first, second) = Desk::seeded_with_second(&[A, B]);
    assert_eq!(desk.ops().switch(A, second), Ok(true), "switched");
    assert_eq!(
        desk.calls[..3],
        [
            Call::Detach(A),
            Call::Materialize(A, kinds(&["ema"])),
            Call::Follow
        ],
        "the session's order, then the drawings follow"
    );
    assert_eq!(desk.shows(A), Some(second));
    assert_eq!(desk.shows(B), Some(first), "the other pane is untouched");
    assert_eq!(desk.label(A), "Second");
    assert_eq!(
        desk.store.book().active_id(),
        second,
        "the default follows the pick"
    );
    assert!(desk.store.is_dirty(), "the save clock started");

    desk.calls.clear();
    assert_eq!(desk.ops().switch(A, second), Ok(false), "already there");
    assert!(
        !desk.calls.contains(&Call::Follow),
        "no follow-up for a no-op"
    );
}

#[test]
fn switching_is_refused_mid_gesture_and_changes_nothing() {
    let (mut desk, first, second) = Desk::seeded_with_second(&[A]);
    desk.panes[0].facts.gesture_in_flight = true;
    let refused = desk.ops().switch(A, second);
    assert_eq!(refused, Err(LayoutError::GestureInFlight));
    assert!(desk.calls.is_empty(), "nothing detached or materialized");
    assert_eq!(desk.shows(A), Some(first));
}

#[test]
fn deleting_moves_every_pane_showing_it_to_its_left_neighbour() {
    let (mut desk, first, second) = Desk::seeded_with_second(&[A, B, C]);
    desk.ops().switch(A, second).expect("A");
    desk.ops().switch(C, second).expect("C");
    assert_eq!(
        panes_on_count(&desk, second),
        2,
        "counted before the delete"
    );
    desk.calls.clear();

    assert_eq!(
        desk.ops().delete(second),
        Ok(first),
        "the neighbour it moved to"
    );
    for at in [A, B, C] {
        assert_eq!(desk.shows(at), Some(first), "{at:?}");
        assert_eq!(desk.label(at), "Layout 1", "{at:?}");
    }
    let moved = desk
        .calls
        .iter()
        .filter(|call| matches!(call, Call::Detach(_)));
    assert_eq!(moved.count(), 2, "only the panes that showed it moved");
    assert!(desk.store.book().get(second).is_none(), "gone");
}

#[test]
fn deleting_is_refused_whole_when_a_pane_is_mid_gesture_or_it_is_the_last() {
    let (mut desk, _, second) = Desk::seeded_with_second(&[A, B]);
    desk.ops().switch(A, second).expect("A");
    desk.ops().switch(B, second).expect("B");
    desk.panes[1].facts.gesture_in_flight = true;
    desk.calls.clear();
    assert_eq!(desk.ops().delete(second), Err(LayoutError::GestureInFlight));
    assert!(desk.calls.is_empty(), "a refusal midway moves none");
    assert_eq!(desk.shows(A), Some(second));

    let mut lone = Desk::new(&[A]);
    lone.ops().seed_new();
    let only = lone.store.book().active_id();
    assert_eq!(lone.ops().delete(only), Err(LayoutError::Last));
}

#[test]
fn renaming_relabels_every_pane_on_it() {
    let (mut desk, first, second) = Desk::seeded_with_second(&[A, B, C]);
    desk.ops().switch(B, second).expect("B");
    assert_eq!(desk.ops().rename(first, "Scalp"), Ok(true));
    assert_eq!((desk.label(A), desk.label(C)), ("Scalp", "Scalp"));
    assert_eq!(
        desk.label(B),
        "Second",
        "a pane on another layout keeps its name"
    );
    assert_eq!(desk.ops().rename(first, "Scalp"), Ok(false), "same name");
}

#[test]
fn creating_puts_the_new_layout_on_the_pane_that_asked() {
    let (mut desk, first, _) = Desk::seeded_with_second(&[A, B]);
    let made = desk.ops().create_at(B, Some("Fresh")).expect("created");
    assert_eq!(desk.shows(B), Some(made));
    assert_eq!(desk.shows(A), Some(first));
    assert_eq!(desk.label(B), "Fresh");
}

#[test]
fn a_new_pane_takes_its_flow_panes_layout_before_the_focused_panes() {
    let (mut desk, first, second) = Desk::seeded_with_second(&[A, C]);
    desk.ops().switch(A, second).expect("A");
    desk.focused = C;
    let d = (3, PaneSide::Flow);
    desk.add(B, 30);
    desk.add(d, 40);
    desk.ops().seed_new();
    assert_eq!(
        desk.shows(B),
        Some(second),
        "its tab's flow pane, not the focused C"
    );
    assert_eq!(desk.shows(d), Some(first), "the focused C, not the default");
    assert_eq!(
        desk.store.book().active_id(),
        second,
        "the default was second"
    );
}

#[test]
fn the_hook_switches_built_panes_and_hands_back_the_unbuilt_ones() {
    let (mut desk, first, second) = Desk::seeded_with_second(&[A]);
    let opening = desk.ops().pane_layouts_hook(1, "Second, Layout 1");
    assert_eq!(
        desk.shows(A),
        Some(second),
        "the built flow pane switched now"
    );
    assert_eq!(
        opening,
        [(B, first)],
        "the context pane opens on it once built"
    );
}
