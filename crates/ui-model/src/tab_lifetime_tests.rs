use super::*;
use crate::scratch::ScratchDir;
use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_chart_interaction::pane::PaneSide;
use quantick_stores::paths::ResolvedStorePaths;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_workspace::indicator_document::SavedKind;
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::WorkspaceId;

/// Workspace files over a fresh scratch directory; nothing on disk yet.
fn files(dir: &ScratchDir) -> WorkspaceFiles {
    let paths = ResolvedStorePaths {
        symbols: dir.join("symbols.toml"),
        chart_layers: dir.join("chart_layers.toml"),
        footprint_settings: dir.join("footprint.toml"),
        indicator_presets: dir.join("indicator_presets.toml"),
        ui_state: dir.join("ui_state.toml"),
        bubble_assets: dir.join("bubble_assets.toml"),
    };
    let layouts = LayoutStore::new(
        LayoutBook::starter(Vec::new()),
        dir.join("layouts.toml"),
        false,
    );
    let book = WorkspaceBookStore::open_at(dir.join("workspaces.toml"));
    WorkspaceFiles::new(paths, layouts, book, dir.join("trades"))
}

fn slot(tab: u64, pane: u64) -> TabSlot {
    TabSlot {
        workspace: WorkspaceId(0),
        pane,
        tab,
        side: PaneSide::Flow,
        slot: SlotId(1),
    }
}

/// Closing tab 1 retires its indicator slots, its book row and each of its
/// panes' layout membership; tab 2 keeps all three.
#[test]
fn a_closed_tab_is_forgotten_by_every_owner_and_its_neighbour_is_not() {
    let dir = ScratchDir::new("tab-lifetime");
    let mut files = files(&dir);
    let mut registry = IndicatorRegistry::new(WorkspaceId(0));
    let session = files.layouts_mut().session_mut();
    let layout = Some(session.book().active_id());
    let views = [(1, 10), (1, 11), (2, 20)].map(|(tab, pane)| {
        registry.register_restored(slot(tab, pane), SavedKind::native("vwap"));
        session.register_in(tab, pane, layout)
    });
    for tab in [1, 2] {
        files.book_mut().book_mut().open_tab(tab);
    }
    let seeded = views.each_ref().map(|view| view.layout().is_some());
    assert_eq!(seeded, [true; 3], "every pane joined a layout");

    forget_tab(&mut registry, &mut files, 1, [10, 11]);

    assert!(!registry.contains(slot(1, 10)), "tab 1's slot is gone");
    assert!(registry.contains(slot(2, 20)), "tab 2's slot stays");
    let book = files.book_mut().book();
    assert!(book.tab_state(1).is_none(), "tab 1's book row is gone");
    assert!(book.tab_state(2).is_some(), "tab 2's book row stays");
    let held = views.map(|view| view.layout().is_some());
    assert_eq!(held, [false, false, true], "only tab 1's panes left");
}
