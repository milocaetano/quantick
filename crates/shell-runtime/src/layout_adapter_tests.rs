#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The layout adapter over session tabs on the test shell, its chrome a
//! recording fake: the strip's addressed actions, the dialogs they open and
//! answer, a delete, a context pane's move and a reload after an import.

use std::time::Instant;

use quantick_chart_interaction::pane::PaneSide;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_session::pane_stack::TabPane as _;
use quantick_session::tab::Tab;
use quantick_session::tab::test_support::{FakePort, TestPane, TestShell, TestTab};
use quantick_session::tab_core::Now;
use quantick_stores::script_library::ScriptLibrary;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::indicator_manager::IndicatorManager;
use quantick_ui_model::layout_dialogs::{self, Effects, Intent, Model, StripAction};
use quantick_ui_model::tab_layout::PaneByAddress as _;
use quantick_workspace::arrangement::{Arrangement, TabId};
use quantick_workspace::canvas_layout::CanvasLayout;
use quantick_workspace::layout_document::{LayoutBook, LayoutError, LayoutId};
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::WorkspaceId;

use super::{LayoutAdapter, LayoutChrome};
use quantick_control_handlers::layout::LayoutOwner as _;

quantick_test_support::scratch!();

const TAB: u64 = 7;
const FLOW: PaneSide = PaneSide::Flow;
const TOP: PaneSide = PaneSide::Time(0);

/// What the adapter asked of the window's chrome, and the dialogs it runs.
#[derive(Default)]
struct Chrome {
    notes: Vec<String>,
    moved: Vec<(u64, usize, usize)>,
    left: Vec<(u64, PaneSide)>,
    dialogs: layout_dialogs::State,
}

impl LayoutChrome<TestShell> for Chrome {
    fn note(&mut self, message: String, _now: Instant) {
        self.notes.push(message);
    }
    fn context_pane_moved(&mut self, tab: u64, from: usize, to: usize) {
        self.moved.push((tab, from, to));
    }
    fn leave_inline_edit(&mut self, _tabs: &mut Arrangement<TestTab>, tab: u64, side: PaneSide) {
        self.left.push((tab, side));
    }
    fn layout_dialog(&mut self, intent: Intent) -> Effects {
        <Model as quantick_ui_model::Model>::update(&mut self.dialogs, intent)
    }
}

/// Tab `TAB` on `binance`/`TESTUSDT`: flow pane 10 and `context` one-minute
/// panes from 11 up, every pane on the book's active layout.
struct Desk {
    _dir: ScratchDir,
    tabs: Arrangement<TestTab>,
    indicators: IndicatorManager,
    store: LayoutStore,
    book: WorkspaceBookStore,
    chrome: Chrome,
}

impl Desk {
    fn new(context: u64) -> Self {
        let dir = ScratchDir::new("layout-adapter");
        let now = Now {
            at: Instant::now(),
            wall_ms: 0,
        };
        let (feed, symbol) = ("binance".into(), "TESTUSDT".into());
        let port = FakePort::default();
        let tabs_dir = dir.join("tab");
        let mut tab = Tab::new(10, feed, symbol, TICK.of(50), port, tabs_dir, now);
        (tab.time_panes).extend((0..context).map(|slot| TestPane::time(11 + slot, 60_000)));
        let canvas = [CanvasLayout::Single, CanvasLayout::TimeAndFlow];
        tab.set_layout(
            canvas
                .get(context as usize)
                .copied()
                .unwrap_or(CanvasLayout::TimeTimeAndFlow),
        );
        tab.focus = FLOW;
        let mut tabs = Arrangement::new(WorkspaceId(1), TabId(TAB), tab);
        let book = LayoutBook::starter(Vec::new());
        let mut store = LayoutStore::new(book, dir.join("layouts.toml"), false);
        let named = Some(store.book().active_id());
        for pane in tabs.runtime_mut(0).panes_mut() {
            let pane: &mut TestPane = pane;
            pane.layout.view = store.session_mut().register_in(TAB, pane.id, named);
            store.session_mut().seed(pane.id, None, None);
        }
        store.take_flush();
        let presets = dir.join("indicator-presets.toml");
        let indicators =
            IndicatorManager::new(WorkspaceId(1), ScriptLibrary::default(), &presets, now.at);
        let book = WorkspaceBookStore::open_at(dir.join("workspaces.toml"));
        Self {
            _dir: dir,
            tabs,
            indicators,
            store,
            book,
            chrome: Chrome::default(),
        }
    }

    fn adapter(&mut self) -> LayoutAdapter<'_, TestShell, &mut Chrome> {
        LayoutAdapter {
            active: self.tabs.active_index(),
            tabs: &mut self.tabs,
            indicators: &mut self.indicators,
            store: &mut self.store,
            book: &self.book,
            chrome: &mut self.chrome,
        }
    }

    fn on(&mut self, side: PaneSide) -> LayoutId {
        self.adapter().reads().pane_layout(TAB, side)
    }

    fn focused(&self) -> PaneSide {
        self.tabs[0].focused_side()
    }

    fn name(&self, id: LayoutId) -> String {
        self.store.book().get(id).expect("a layout").name.clone()
    }
}

/// A footer's switch and create focus their own pane while the neighbour has
/// it, and answer the call that lands there; the neighbour keeps its layout.
#[test]
fn a_footer_action_lands_on_its_pane_and_focuses_it() {
    let mut desk = Desk::new(1);
    let first = desk.on(FLOW);
    desk.tabs.runtime_mut(0).focus = FLOW;
    let second = desk.adapter().create_layout(Some("levels"));
    let second = second.expect("second");
    desk.adapter().switch_pane_layout(TAB, FLOW, first).unwrap();
    desk.tabs.runtime_mut(0).focus = FLOW;

    let switch = (desk.adapter())
        .apply_strip_action_at(TAB, TOP, StripAction::Switch(second))
        .expect("a call");
    assert_eq!(desk.focused(), TOP);
    let named = quantick_control_wire::workspace::switch_layout(second.0);
    assert_eq!((switch.id, switch.input), (named.id, named.input));
    desk.adapter().switch_layout(second).unwrap();
    assert_eq!((desk.on(TOP), desk.on(FLOW)), (second, first));

    desk.tabs.runtime_mut(0).focus = FLOW;
    let create = (desk.adapter())
        .apply_strip_action_at(TAB, TOP, StripAction::Create)
        .expect("a call");
    assert_eq!(desk.focused(), TOP);
    assert_eq!(create.id, "layout.tab.create");
    assert_eq!(create.input, serde_json::json!({}));
    desk.adapter().create_layout(None).unwrap();
    let third = desk.on(TOP);
    assert!(third != first && third != second);
    assert_eq!(desk.on(FLOW), first, "the neighbouring pane is untouched");
    assert!(desk.chrome.notes.is_empty(), "{:?}", desk.chrome.notes);
}

/// A rename opens on the addressed pane, commits through the dialog, focuses
/// the pane it was opened from and relabels every pane on the layout; a blank
/// name renames nothing.
#[test]
fn a_rename_opens_on_its_pane_and_commits_through_the_dialog() {
    let mut desk = Desk::new(1);
    let layout = desk.on(TOP);
    desk.tabs.runtime_mut(0).focus = FLOW;
    let begin = StripAction::BeginRename(layout);
    assert!((desk.adapter().apply_strip_action_at(TAB, TOP, begin)).is_none());
    let rename = desk.chrome.dialogs.rename().expect("the rename box");
    assert_eq!((rename.tab, rename.pane, rename.layout), (TAB, TOP, layout));
    assert_eq!(rename.draft, desk.name(layout));

    desk.tabs.runtime_mut(0).focus = FLOW;
    let commit = StripAction::CommitRename(layout, "shared".to_owned());
    let rename = desk.adapter().apply_strip_action_at(TAB, TOP, commit);
    let rename = rename.expect("a call");
    assert_eq!(rename.id, "layout.tab.rename");
    let asked = serde_json::json!({ "layout_id": layout.0.to_string(), "new_name": "shared" });
    assert_eq!(rename.input, asked);
    desk.adapter().rename_layout(layout, "shared").unwrap();
    assert_eq!(desk.name(layout), "shared");
    assert_eq!(desk.focused(), TOP);
    for side in [FLOW, TOP] {
        let pane = desk.tabs.pane_at((TAB, side)).unwrap();
        assert_eq!(pane.layout.label, "shared", "{side:?}");
    }

    // The box finished by a key goes back to its pane, kept or cancelled.
    let kept = Effects::Rename {
        layout,
        name: "kept".to_owned(),
        target: Some((TAB, TOP)),
    };
    let cancelled = Effects::Focus {
        tab: TAB,
        pane: TOP,
    };
    for (effect, calls) in [(kept, 1), (cancelled, 0)] {
        desk.tabs.runtime_mut(0).focus = FLOW;
        let asked = desk.adapter().settle_strips(vec![effect], Vec::new());
        assert_eq!((asked.len(), desk.focused()), (calls, TOP));
    }

    let blank = StripAction::CommitRename(layout, "   ".to_owned());
    assert!((desk.adapter().apply_strip_action_at(TAB, TOP, blank)).is_none());
    assert_eq!(desk.name(layout), "shared", "a blank name renames nothing");

    desk.adapter().begin_layout_rename(layout);
    assert!(desk.chrome.dialogs.rename().is_some());
    assert!((desk.adapter().apply_strip_action(StripAction::CancelRename)).is_none());
    assert!(desk.chrome.dialogs.rename().is_none());
}

/// An action addressed to a pane the tab never built is refused and told
/// to the trader, nothing moved; a layout the strip does not hold is too.
#[test]
fn an_action_on_a_pane_never_built_is_refused_and_told() {
    let mut desk = Desk::new(0);
    let layout = desk.on(FLOW);
    let unbuilt = PaneSide::Time(3);
    let refused = (desk.adapter()).apply_strip_action_at(TAB, unbuilt, StripAction::Create);
    assert!(refused.is_none());
    assert_eq!(desk.chrome.notes, [LayoutError::Unknown.to_string()]);
    assert_eq!(desk.store.book().layouts().len(), 1, "nothing was made");
    assert_eq!(desk.focused(), FLOW);

    let missing = StripAction::Switch(LayoutId(9_999));
    assert!((desk.adapter().apply_strip_action_at(TAB, FLOW, missing)).is_none());
    assert_eq!(desk.chrome.notes.len(), 2, "{:?}", desk.chrome.notes);
    assert_eq!(desk.on(FLOW), layout);
    let unknown = desk.adapter().switch_call_at(5);
    assert_eq!(unknown, Err(LayoutError::Unknown));
}

/// A delete waits on the confirmation; confirmed, the layout goes and the
/// pane on it moves to its neighbour. Unconfirmed, nothing goes.
#[test]
fn a_delete_waits_on_its_confirmation_and_moves_the_pane_to_the_neighbour() {
    let mut desk = Desk::new(1);
    let first = desk.on(FLOW);
    desk.tabs.runtime_mut(0).focus = TOP;
    let second = desk.adapter().create_layout(Some("levels")).unwrap();
    assert_eq!(desk.on(TOP), second);
    let count = quantick_ui_model::layout_ops::panes_on_count(&desk.adapter(), second);
    assert_eq!(count, 1);

    assert!(
        (desk
            .adapter()
            .apply_strip_action(StripAction::Delete(second)))
        .is_none()
    );
    assert_eq!(desk.chrome.dialogs.pending_delete(), Some(second));
    desk.adapter()
        .chrome
        .layout_dialog(Intent::AnswerDelete(false));
    assert!(desk.store.book().get(second).is_some(), "cancelled");

    assert!(
        (desk
            .adapter()
            .apply_strip_action(StripAction::Delete(second)))
        .is_none()
    );
    desk.adapter().confirm_layout_delete();
    assert!(desk.chrome.dialogs.pending_delete().is_none());
    assert!(desk.store.book().get(second).is_none(), "deleted");
    assert_eq!(desk.on(TOP), first, "moved to the neighbour");
    assert!(desk.chrome.notes.is_empty(), "{:?}", desk.chrome.notes);

    assert_eq!(
        desk.adapter().delete_layout(first),
        Err(LayoutError::Last),
        "the last layout stays"
    );
}

/// A context chart's move carries its indicator registrations and tells the
/// settings dialog; a move the stack refuses tells nobody.
#[test]
fn moving_a_context_pane_tells_the_settings_dialog() {
    let mut desk = Desk::new(2);
    let top = desk.tabs.pane_at((TAB, TOP)).unwrap().id;
    assert!(desk.adapter().move_context_pane(TAB, 1, 2));
    let lower = desk.tabs.pane_at((TAB, PaneSide::Time(1))).unwrap();
    assert_eq!(lower.id, top, "the top chart moved down");
    assert_eq!(desk.chrome.moved, [(TAB, 1, 2)]);

    assert!(!desk.adapter().move_context_pane(TAB, 1, 9));
    assert!(!desk.adapter().move_context_pane(99, 1, 2));
    assert_eq!(desk.chrome.moved.len(), 1, "a refused move tells nobody");
}

/// A reload after an import closes the rename box, puts every pane back on
/// the book read from disk and leaves the layouts unblocked.
#[test]
fn a_reload_closes_the_dialogs_and_reopens_every_pane() {
    let mut desk = Desk::new(1);
    let layout = desk.on(FLOW);
    // The context pane leaves for a layout the disk book does not have, so
    // the reload has something to put back.
    desk.tabs.runtime_mut(0).focus = TOP;
    let extra = desk.adapter().create_layout(Some("levels"));
    let extra = extra.expect("a second layout");
    assert_eq!((desk.on(FLOW), desk.on(TOP)), (layout, extra));
    assert_eq!(desk.store.book().layouts().len(), 2);
    desk.adapter().begin_layout_rename(layout);
    assert!(desk.chrome.dialogs.rename().is_some());
    let legacy = desk._dir.join("indicators.toml");
    desk.adapter().reload_layouts(&["market_settings"], &legacy);
    assert!(
        desk.chrome.dialogs.rename().is_none(),
        "the reload reached the dialogs"
    );
    assert_eq!(desk.store.book().layouts().len(), 1);
    let active = desk.store.book().active_id();
    assert_eq!((desk.on(FLOW), desk.on(TOP)), (active, active));
}

/// The autosave switch refuses a pane the adapter cannot scope.
#[test]
fn drawing_autosave_refuses_a_pane_it_cannot_scope() {
    let mut desk = Desk::new(0);
    let refused = desk.adapter().drawing_autosave(TAB, 999, Some(true));
    assert!(
        matches!(refused, Err(quantick_stores::StoreError::Refused(_))),
        "{refused:?}"
    );
}

/// `layout.strip.open` opens the focused pane's strip, and none while that pane
/// draws no label.
#[test]
fn the_strip_opens_over_the_focused_pane_only_where_a_label_stands() {
    let mut desk = Desk::new(1);
    let active = desk.on(FLOW);
    assert!(!desk.adapter().open_layout_strip(), "nothing drawn yet");
    let rect = quantick_chart::geometry::PixelRect {
        left: 0.0,
        top: 0.0,
        right: 100.0,
        bottom: 28.0,
    };
    let frame = layout_dialogs::StripFrame {
        strips: vec![((TAB, FLOW), rect, active)],
        ..Default::default()
    };
    desk.chrome.layout_dialog(Intent::StripFrame(frame));
    assert!(desk.adapter().open_layout_strip());
    assert!(desk.chrome.dialogs.strip_open((TAB, FLOW)));
    desk.tabs.runtime_mut(0).focus = TOP;
    assert!(
        !desk.adapter().open_layout_strip(),
        "the chart on focus floats"
    );
    assert_eq!(super::open_strip_call().id, "layout.strip.open");
}
