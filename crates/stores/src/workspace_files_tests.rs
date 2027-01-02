//! What the window's files adopt from a restored workspace, over scratch.

use std::time::Instant;

use quantick_workspace::arrangement_document::{DeclaredLayout, SavedTab};
use quantick_workspace::indicator_document::{SavedIndicator, SavedKind};
use quantick_workspace::layout_document::{LayoutBook, LayoutId};
use quantick_workspace::layout_store::LayoutStore;

use crate::paths::ResolvedStorePaths;
use crate::scratch::ScratchDir;
use crate::workspace_files::WorkspaceFiles;
use crate::workspaces::WorkspaceBookStore;
use quantick_workspace::workspace_document::{NamedArrangement, Workspace};
use quantick_workspace::workspace_recipe::WorkspaceRecipe;

/// Workspace files over a fresh scratch directory; nothing on disk yet.
pub(crate) fn scratch_files(label: &str) -> (ScratchDir, WorkspaceFiles) {
    let dir = ScratchDir::new(label);
    let paths = ResolvedStorePaths {
        symbols: dir.join("symbols.toml"),
        chart_layers: dir.join("chart_layers.toml"),
        footprint_settings: dir.join("footprint.toml"),
        indicator_presets: dir.join("indicator_presets.toml"),
        ui_state: dir.join("ui_state.toml"),
        bubble_assets: dir.join("bubble_assets.toml"),
    };
    let layouts = LayoutStore::new(LayoutBook::default(), dir.join("layouts.toml"), false);
    let book = WorkspaceBookStore::open_at(dir.join("workspaces.toml"));
    let files = WorkspaceFiles::new(paths, layouts, book, dir.join("trades"));
    (dir, files)
}

/// Panes saved on a removed bar kind open on the default tick bar, keeping
/// their indicators, and the trader is told.
#[test]
fn a_saved_pane_on_a_removed_bar_kind_opens_on_tick_and_says_so() {
    let mut tab = SavedTab::new("mt5", "WINZ26", DeclaredLayout::Flow, "trades:5000");
    let mut recipe = WorkspaceRecipe::default();
    recipe.panes[0].bars = Some("trades:5000".to_owned());
    recipe.panes[0].indicators.push(SavedIndicator {
        kind: SavedKind::native("native.ema"),
        hidden: false,
        mouse_vertical_line: false,
        inputs: Vec::new(),
        plot_styles: Vec::new(),
    });
    tab.workspace_copy = Some(recipe.clone());
    tab.workspace_settled = Some(recipe.clone());
    let mut saved = Workspace::new(false, None, 0, vec![tab], None);
    saved.parked.push(saved.tabs[0].clone());
    let text = toml::to_string(&saved).unwrap();

    let (_dir, mut files) = scratch_files("workspace-files-removed-bar");
    std::fs::write(files.ui_state_path(), &text).unwrap();
    let loaded = crate::ui_state::load(files.ui_state_path());

    let tick = quantick_engine::bar_registry::definitions::TICK.default_config();
    let tick = tick.to_config_string();
    for tab in loaded.tabs.iter().chain(&loaded.parked) {
        assert_eq!(tab.flow_bars, tick);
        let copy = tab.workspace_copy.as_ref().expect("the copy is kept");
        assert_eq!(copy.panes[0].bars.as_deref(), Some(tick.as_str()));
        assert_eq!(copy.panes[0].indicators, recipe.panes[0].indicators);
        let settled = tab
            .workspace_settled
            .as_ref()
            .expect("kept beside the copy");
        assert_eq!(settled.panes[0].bars.as_deref(), Some(tick.as_str()));
    }
    assert_eq!(loaded.tabs.len(), 1);
    let said = files.adopt_saved_settings(&loaded).expect("a notice");
    assert!(said.contains("it opens on tick"), "{said}");
}

/// The settings a restore hands the files: autosave to the book, the
/// installation fields to the session, the on-disk flag from the file itself,
/// and the parked notice back to the window.
#[test]
fn adopting_saved_settings_takes_autosave_the_on_disk_flag_and_the_parked_notice() {
    let parked = SavedTab::new("mt5", "WINZ26", DeclaredLayout::Flow, "tick:50");
    // (row, a file on disk, autosave, parked tabs, notice)
    let rows = [
        ("nothing saved", false, false, Vec::new(), None),
        ("a saved file with autosave", true, true, Vec::new(), None),
        (
            "a parked tab",
            true,
            false,
            vec![parked],
            Some("1 tab waiting for mt5"),
        ),
    ];
    for (row, on_disk, auto_save, parked, notice) in rows {
        let (_dir, mut files) = scratch_files("workspace-files-adopt");
        if on_disk {
            std::fs::write(files.ui_state_path(), "").unwrap();
        }
        let mut workspace = Workspace::new(false, None, 0, Vec::new(), None);
        workspace.auto_save = auto_save;
        workspace.parked = parked.clone();
        workspace.recent_workspaces = vec!["desk.toml".to_owned()];

        let said = files.adopt_saved_settings(&workspace);

        assert_eq!(said.as_deref(), notice, "{row}: notice");
        assert_eq!(files.book().autosave(), auto_save, "{row}: autosave");
        assert_eq!(files.session().saved(), on_disk, "{row}: on-disk flag");
        assert!(!files.session().save_on_exit(), "{row}: save on exit");
        assert_eq!(files.session().parked(), parked, "{row}: parked");
        assert_eq!(files.session().recent(), ["desk.toml"], "{row}: recent");
    }
}

/// A tab waiting for its market, at startup or in a bookmark, keeps the
/// private layouts it names: only one no tab names goes.
#[test]
fn a_tab_that_could_not_open_keeps_its_private_layouts() {
    let (_dir, mut files) = scratch_files("workspace-files-prune");
    let mut layouts = LayoutBook::default();
    let strip = layouts.active_id();
    let mut copy = || layouts.make_private_copy(strip).unwrap();
    let [open, waiting, listed, listed_waiting, orphan] = std::array::from_fn(|_| copy());
    files.layouts_mut().set_book(layouts);
    let on = |layout: LayoutId| {
        let mut tab = SavedTab::new("mt5", "WINZ26", DeclaredLayout::Flow, "tick:50");
        tab.flow_layout = Some(layout.0);
        tab
    };
    let mut workspace = Workspace::new(false, None, 0, vec![on(open)], None);
    workspace.parked = vec![on(waiting)];
    workspace.saved = vec![NamedArrangement {
        name: "Morning".to_owned(),
        window: None,
        active_tab: 0,
        tabs: vec![on(listed)],
        parked: vec![on(listed_waiting)],
        chrome: None,
    }];

    files.prune_after_restore(&[], Instant::now());
    let unread = files.layouts().book().get(open).is_some();
    assert!(unread, "a desk that could not be read drops nothing");

    files.adopt_saved_settings(&workspace);
    files.prune_after_restore(&workspace.tabs, Instant::now());
    // An open tab beside each waiting one, on its layout, closes.
    let session = files.layouts_mut().session_mut();
    for (pane, shared) in [(1, waiting), (2, listed), (3, listed_waiting)] {
        session.register_in(pane, pane, Some(shared));
        session.own_copies([(pane, pane)]);
        session.remove_pane(pane);
    }

    let kept = |id| files.layouts().book().get(id).is_some();
    for (row, id, keeps) in [
        ("an open tab's", open, true),
        ("a parked tab's", waiting, true),
        ("a bookmarked tab's", listed, true),
        ("a bookmark's parked tab's", listed_waiting, true),
        ("one no tab names", orphan, false),
    ] {
        assert_eq!(kept(id), keeps, "{row}");
    }
}
