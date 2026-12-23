use super::*;
use quantick_chart::indicator_session::IndicatorEvent;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control::wire::WireU64;
use quantick_indicators::IndicatorDescriptor;
use quantick_workspace::layout_document::LayoutBook;
use std::path::PathBuf;

const WORKSPACE: WorkspaceId = WorkspaceId(1);
const A: PaneAt = (1, PaneSide::Flow);
const B: PaneAt = (2, PaneSide::Flow);
/// A pane on no strip layout: no mirror reaches it.
const OFF: PaneAt = (3, PaneSide::Flow);

/// The entry a native "ema" add records.
fn ema() -> SavedIndicator {
    SavedIndicator {
        kind: SavedKind::native("ema"),
        hidden: false,
        mouse_vertical_line: false,
        inputs: Vec::new(),
        plot_styles: Vec::new(),
    }
}

/// What a fake pane's worker was sent, in order.
#[derive(Debug, Clone, PartialEq)]
enum Sent {
    Add(SlotId),
    SetInputs(SlotId, Vec<InputValue>),
    Remove(SlotId),
    Other,
}

struct FakePane {
    id: u64,
    shows: Option<LayoutId>,
    views: IndicatorViews,
    sent: Vec<Sent>,
}

impl IndicatorHost for FakePane {
    fn pane_id(&self) -> u64 {
        self.id
    }
    fn add(&mut self, source: IndicatorSource) -> SlotId {
        let slot = self.views.allocate_slot(source.kind_id());
        self.sent.push(Sent::Add(slot));
        slot
    }
    fn remove(&mut self, slot: SlotId) {
        self.views.remove(slot);
        self.sent.push(Sent::Remove(slot));
    }
}

struct Panes<'a>(&'a mut Vec<(PaneAt, FakePane)>);

impl PaneReads for Panes<'_> {
    fn workspace(&self) -> WorkspaceId {
        WORKSPACE
    }
    fn addresses(&self) -> Vec<PaneAt> {
        self.0.iter().map(|(at, _)| *at).collect()
    }
    fn pane(&self, at: PaneAt) -> Option<PaneRead<'_>> {
        let (_, pane) = self.0.iter().find(|(address, _)| *address == at)?;
        Some(PaneRead {
            id: pane.id,
            shows: pane.shows,
            named: None,
            views: &pane.views,
        })
    }
}

impl IndicatorPanes for Panes<'_> {
    type Pane = FakePane;
    fn host(&mut self, at: PaneAt) -> Option<&mut FakePane> {
        let found = self.0.iter_mut().find(|(address, _)| *address == at);
        found.map(|(_, pane)| pane)
    }
    fn views_mut(&mut self, at: PaneAt) -> Option<&mut IndicatorViews> {
        self.host(at).map(|pane| &mut pane.views)
    }
    fn send(&mut self, at: PaneAt, command: IndicatorCommand) {
        let sent = match command {
            IndicatorCommand::SetInputs { slot, values, .. } => Sent::SetInputs(slot, values),
            _ => Sent::Other,
        };
        self.host(at).expect("sent to a known pane").sent.push(sent);
    }
}

/// Panes A and B on the active layout, OFF on none, over an empty layout.
struct Desk {
    panes: Vec<(PaneAt, FakePane)>,
    registry: IndicatorRegistry,
    store: LayoutStore,
    library: ScriptLibrary,
    orders: crate::input_orders::InputOrders,
}

impl Desk {
    fn new() -> Self {
        let store = LayoutStore::new(
            LayoutBook::starter(Vec::new()),
            PathBuf::from("unused"),
            true,
        );
        let active = Some(store.book().active_id());
        let pane = |id, shows| FakePane {
            id,
            shows,
            views: IndicatorViews::new(),
            sent: Vec::new(),
        };
        Self {
            panes: vec![
                (A, pane(10, active)),
                (B, pane(20, active)),
                (OFF, pane(30, None)),
            ],
            registry: IndicatorRegistry::new(WORKSPACE),
            store,
            library: ScriptLibrary::default(),
            orders: Default::default(),
        }
    }

    fn layout(&mut self) -> IndicatorLayout<'_, Panes<'_>> {
        IndicatorLayout {
            panes: Panes(&mut self.panes),
            registry: &mut self.registry,
            store: &mut self.store,
            library: &self.library,
            orders: &mut self.orders,
            now: Instant::now(),
        }
    }

    fn pane(&mut self, at: PaneAt) -> &mut FakePane {
        let found = self.panes.iter_mut().find(|(address, _)| *address == at);
        &mut found.expect("known pane").1
    }

    fn entries(&self) -> &[SavedIndicator] {
        let layout = self.store.book().active_id();
        &self
            .store
            .book()
            .get(layout)
            .expect("active layout")
            .indicators
    }

    fn slots(&self, (tab, side): PaneAt) -> Vec<SlotId> {
        self.registry.layout_slots_at(tab, side)
    }

    fn target(&self, at: PaneAt) -> wire::Target {
        let id = self
            .panes
            .iter()
            .find(|(a, _)| *a == at)
            .expect("pane")
            .1
            .id;
        wire::Target {
            tab_id: WireU64::new(at.0),
            pane_id: WireU64::new(id),
        }
    }

    /// Add a native on A through the native call, mirrored onto B.
    fn add_native(&mut self) -> SlotId {
        let target = self.target(A);
        let edit = wire::Prepared::Add("ema".into());
        SlotId(
            self.layout()
                .native_apply(&target, None, edit)
                .expect("added"),
        )
    }

    /// The worker answers `slot` on `at`: its view is born.
    fn born(&mut self, at: PaneAt, slot: SlotId, overlay: bool) {
        let descriptor = IndicatorDescriptor {
            title: "EMA".into(),
            short_title: None,
            overlay,
            plots: Vec::new(),
            fills: Vec::new(),
            inputs: Vec::new(),
        };
        self.pane(at).views.apply(IndicatorEvent::Rebuilt {
            slot,
            descriptor,
            columns: Vec::new(),
            bar_paint: Vec::new(),
            rows: 0,
            inputs: Vec::new(),
            stale: None,
        });
    }

    fn view(&mut self, at: PaneAt, slot: SlotId) -> Option<&mut IndicatorView> {
        self.pane(at).views.view_mut(slot)
    }

    fn owner(&mut self, at: PaneAt, slot: SlotId) -> TabSlot {
        self.layout().slot_at(at, slot).expect("addressed slot")
    }
}

#[test]
fn an_add_reaches_every_pane_of_the_layout_and_records_one_entry() {
    let mut desk = Desk::new();
    let revision = desk.store.revision();
    let slot = desk.add_native();
    assert_eq!(desk.slots(A), vec![slot], "origin carries the slot");
    assert_eq!(desk.slots(B).len(), 1, "the mirror adds it on B");
    assert!(
        desk.slots(OFF).is_empty(),
        "a pane off the layout is left alone"
    );
    assert_eq!(desk.entries(), [ema()]);
    assert!(desk.store.revision() > revision, "the save clock starts");
}

#[test]
fn a_hide_toggles_born_views_and_queues_unborn_ones() {
    let mut desk = Desk::new();
    let slot = desk.add_native();
    let mirrored = desk.slots(B)[0];
    desk.born(A, slot, false);
    let target = desk.target(A);
    let edit = wire::Prepared::Hidden(true);
    desk.layout()
        .native_apply(&target, Some(slot.0), edit)
        .expect("hidden");
    assert!(desk.view(A, slot).expect("born").hidden);
    assert!(desk.entries()[0].hidden, "the entry records it");
    let queued = desk.owner(B, mirrored);
    assert_eq!(
        desk.registry.pending_hidden(),
        [queued],
        "B hides once born"
    );
}

#[test]
fn committed_inputs_reach_every_worker_and_read_back_durably() {
    let mut desk = Desk::new();
    let slot = desk.add_native();
    let mirrored = desk.slots(B)[0];
    let values = vec![InputValue::Int(21)];
    let target = desk.target(A);
    let edit = wire::Prepared::Inputs(values.clone());
    desk.layout()
        .native_apply(&target, Some(slot.0), edit)
        .expect("inputs");
    let set = |slot| Sent::SetInputs(slot, values.clone());
    assert_eq!(desk.pane(A).sent.last(), Some(&set(slot)));
    assert_eq!(desk.pane(B).sent.last(), Some(&set(mirrored)));
    let owner = desk.owner(B, mirrored);
    let layout = desk.layout();
    let saved = saved_inputs(&layout.panes, layout.registry, layout.store, owner);
    assert_eq!(saved, Some(values));
}

#[test]
fn a_removal_takes_the_slot_off_every_pane_and_the_entry_out() {
    let mut desk = Desk::new();
    let slot = desk.add_native();
    let target = desk.target(A);
    let edit = wire::Prepared::Remove;
    desk.layout()
        .native_apply(&target, Some(slot.0), edit)
        .expect("removed");
    assert!(desk.slots(A).is_empty() && desk.slots(B).is_empty());
    assert!(desk.entries().is_empty());
    assert_eq!(desk.pane(A).sent.last(), Some(&Sent::Remove(slot)));
}

#[test]
fn a_style_edit_on_the_origin_is_worn_or_queued_on_the_others() {
    let mut desk = Desk::new();
    let slot = desk.add_native();
    let mirrored = desk.slots(B)[0];
    desk.born(A, slot, false);
    let style = wire::PlotStyle {
        visible: Some(false),
        color: None,
        width: None,
    };
    let target = desk.target(A);
    let edit = wire::Prepared::Style(0, style);
    desk.layout()
        .native_apply(&target, Some(slot.0), edit)
        .expect("styled");
    let worn = desk.view(A, slot).expect("born").style.clone();
    assert_eq!(desk.entries()[0].plot_styles.len(), worn.plots().len());
    let queued = desk.owner(B, mirrored);
    assert_eq!(desk.registry.pending_styles(), [(queued, worn)]);
}

#[test]
fn native_calls_refuse_what_they_cannot_address() {
    let mut desk = Desk::new();
    let slot = desk.add_native();
    let mut stranger = desk.target(A);
    stranger.pane_id = WireU64::new(99);
    let cases = [
        (
            "unknown pane",
            stranger,
            Some(slot.0),
            IndicatorRefusal::UnknownTabOrPane,
        ),
        (
            "no slot",
            desk.target(A),
            None,
            IndicatorRefusal::MissingSlot,
        ),
        (
            "unborn view",
            desk.target(A),
            Some(slot.0),
            IndicatorRefusal::ViewClosed,
        ),
    ];
    for (row, target, slot, refusal) in cases {
        let edit = wire::Prepared::Hidden(true);
        let answer = desk.layout().native_apply(&target, slot, edit);
        assert_eq!(answer, Err(refusal), "{row}");
    }
}

#[test]
fn native_saved_lists_the_entries_and_which_views_are_live() {
    let mut desk = Desk::new();
    let slot = desk.add_native();
    desk.born(A, slot, false);
    let target = desk.target(A);
    let saved = desk.layout().native_saved(&target).expect("listed");
    let entry = ema();
    assert_eq!(saved, vec![(slot.0, entry, true)]);
}

#[test]
fn a_script_the_library_lacks_still_takes_a_registered_error_slot() {
    let mut desk = Desk::new();
    let kind = SavedKind::Script {
        name: "gone".into(),
    };
    let slot = desk.layout().add(A, &kind).expect("error slot");
    assert_eq!(desk.slots(A), vec![slot], "the layout index holds");
    let view = desk.view(A, slot).expect("shown at once");
    assert!(view.error.is_some(), "the slot says why");
    assert!(desk.pane(A).sent.is_empty(), "nothing reaches the worker");
}

/// A chart saved when the built-ins were Pine names `ema.pine`: it loads the
/// JavaScript twin and saves again under the twin's name.
#[test]
fn a_saved_pine_built_in_loads_and_saves_as_its_javascript_twin() {
    let mut desk = Desk::new();
    desk.library = ScriptLibrary::scan_reporting(std::path::Path::new("no-such-folder"), true).0;
    let old = SavedKind::Script {
        name: "ema.pine".into(),
    };
    let slot = desk.layout().add(A, &old).expect("loads");
    assert_eq!(
        desk.pane(A).sent,
        [Sent::Add(slot)],
        "the twin reaches the worker"
    );
    let owner = desk.owner(A, slot);
    let twin = SavedKind::Script {
        name: "ema.js".into(),
    };
    assert_eq!(desk.registry.kind(owner), Some(&twin));
}

/// A saved chart naming any other Pine file, listed or not, keeps its slot,
/// its saved entry and a sentence saying what to do; nothing reaches the
/// worker.
#[test]
fn a_saved_pine_script_is_an_error_slot_saying_what_to_do() {
    let dir = crate::scratch::ScratchDir::new("saved-pine");
    std::fs::write(dir.join("mine.pine"), "plot(close)\n").unwrap();
    let rows = [
        (
            "mine.pine",
            "mine.pine: Pine is no longer supported; convert the script to JavaScript (.js)",
        ),
        (
            "gone.pine",
            "gone.pine: Pine is no longer supported; convert the script to JavaScript (.js)",
        ),
        (
            "zigzag.pine",
            "zigzag.pine was a built-in indicator and has been removed from the library",
        ),
    ];
    for (name, message) in rows {
        let mut desk = Desk::new();
        desk.library = ScriptLibrary::scan_dir(dir.path());
        let saved = SavedKind::Script { name: name.into() };
        let slot = desk.layout().add(A, &saved).expect("error slot");
        let view = desk.view(A, slot).expect("shown at once");
        let error = view.error.as_ref().map(|error| error.message.as_str());
        assert_eq!(error, Some(message));
        assert!(desk.pane(A).sent.is_empty(), "{name}: nothing is sent");
        let owner = desk.owner(A, slot);
        assert_eq!(desk.registry.kind(owner), Some(&saved), "{name}: kept");
    }
}

#[test]
fn materialising_binds_inputs_and_queues_what_needs_a_view() {
    let mut desk = Desk::new();
    let mut entry = ema();
    entry.hidden = true;
    entry.mouse_vertical_line = true;
    entry.inputs = vec![SavedInput::Int(9)];
    desk.layout().materialise(A, &[entry]);
    let slot = desk.slots(A)[0];
    let owner = desk.owner(A, slot);
    let bound = Sent::SetInputs(slot, vec![InputValue::Int(9)]);
    assert_eq!(desk.pane(A).sent, [Sent::Add(slot), bound]);
    assert_eq!(desk.registry.pending_hidden(), [owner]);
    assert_eq!(desk.registry.pending_mouse_vertical_lines(), [owner]);
}

#[test]
fn the_mouse_guide_refuses_overlays_and_mirrors_onto_born_views() {
    let mut desk = Desk::new();
    let slot = desk.add_native();
    let mirrored = desk.slots(B)[0];
    desk.born(B, mirrored, false);
    desk.born(A, slot, true);
    let origin = (A.0, 10);
    assert!(
        !desk.layout().set_guide(origin, slot, true),
        "an overlay refuses"
    );
    assert!(!desk.entries()[0].mouse_vertical_line, "and writes nothing");
    desk.view(A, slot).expect("born").descriptor.overlay = false;
    assert!(desk.layout().set_guide(origin, slot, true));
    assert!(desk.entries()[0].mouse_vertical_line);
    assert!(desk.view(B, mirrored).expect("born").mouse_vertical_line);
}

#[test]
fn clearing_takes_every_view_off_every_pane_registered_or_not() {
    let mut desk = Desk::new();
    let slot = desk.add_native();
    let mirrored = desk.slots(B)[0];
    desk.born(A, slot, false);
    desk.born(B, mirrored, false);
    // An autostart add: on the pane, never in the registry.
    let unregistered = desk.pane(OFF).views.allocate_slot("ema");
    desk.born(OFF, unregistered, false);
    let revision = desk.store.revision();

    desk.layout().clear_all();
    for (at, slot) in [(A, slot), (B, mirrored), (OFF, unregistered)] {
        assert!(desk.pane(at).views.all().is_empty(), "{at:?} emptied");
        assert_eq!(
            desk.pane(at).sent.last(),
            Some(&Sent::Remove(slot)),
            "{at:?} worker told"
        );
    }
    assert!(
        desk.registry.slot_kinds().is_empty(),
        "the registry emptied"
    );
    assert!(desk.store.revision() > revision, "the save clock starts");
}

#[test]
fn a_pane_that_is_not_there_reads_the_default_layout_and_shows_nothing() {
    let mut desk = Desk::new();
    desk.add_native();
    let active = desk.store.book().active_id();
    let missing = (9, PaneSide::Flow);
    let panes = Panes(&mut desk.panes);
    assert_eq!(strip_layout(&panes, &desk.store, missing), active);
    assert_eq!(shown_count(&panes, &desk.store, missing, active), 0);
    assert_eq!(
        shown_count(&panes, &desk.store, A, active),
        1,
        "A shows the EMA"
    );
}
