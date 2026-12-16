//! The per-tab workspace at the window: one state behind chip and snapshot, an
//! edit that stays on its tab until Save to, and a first run no one can see.
use super::*;
use crate::app::tab_workspaces::live_recipe;
use crate::panel_test_support::TestPass as _;
use quantick_control_handlers::layout::LayoutOwner as _;
use quantick_control_handlers::workspace_book::{save_tab_to, set_tab_workspace};
use quantick_stores::workspaces::{WorkspaceBook, WorkspaceBookStore, WorkspaceLook};

mod workspace_cell_menu;
mod workspace_close_prompts_and_colours;
mod workspace_drawings;
mod workspace_switching_and_first_run;

/// The window's workspace book and its store, as the tests here read them.
pub(super) trait Books {
    fn book(&self) -> &WorkspaceBook;
    fn book_mut(&mut self) -> &mut WorkspaceBook;
    fn store_mut(&mut self) -> &mut WorkspaceBookStore;
}

impl Books for QuantickApp {
    fn book(&self) -> &WorkspaceBook {
        self.runtime.book().book()
    }
    fn book_mut(&mut self) -> &mut WorkspaceBook {
        self.store_mut().book_mut()
    }
    fn store_mut(&mut self) -> &mut WorkspaceBookStore {
        self.runtime.workspace.files.book_mut()
    }
}

/// A desk of two tabs opening together, seeded on the scratch book beside
/// `layouts`.
pub(super) fn two_tabs(layouts: &crate::scratch::ScratchFile) -> (QuantickApp, u64, u64) {
    let (mut app, _evt, _cmd, _book) = test_app();
    app.runtime
        .workspace
        .set_layouts_path(layouts.to_path_buf());
    app.runtime.workspace.files.layouts_mut().set_blocked(false);
    app.arrangement_adapter()
        .open_tab("binance".to_owned(), "OTHERUSDT".to_owned(), None);
    let (first, second) = (app.runtime.tabs.id_at(0), app.runtime.tabs.id_at(1));
    run_frame(&mut app, &egui::Context::default());
    // Held configuration edits are what these tests read; the opt-in
    // autosave path is covered by `autosave_writes_an_edit_through_after_a_quiet_second_and_never_marks`.
    app.book_mut().set_autosave(false);
    (app, first, second)
}

/// [`two_tabs`] on a scratch book named `name`.
fn scratch_desk(name: &str) -> (QuantickApp, u64, u64, crate::scratch::ScratchFile) {
    let layouts = crate::scratch::ScratchFile::new(name, "layouts.toml");
    let (app, first, second) = two_tabs(&layouts);
    (app, first, second, layouts)
}

/// [`scratch_desk`] on the first tab, its book filled to `count` workspaces.
fn desk_of(name: &str, count: usize) -> (QuantickApp, u64, u64, crate::scratch::ScratchFile) {
    let (mut app, first, second, layouts) = scratch_desk(name);
    app.runtime.tabs.select(0);
    fill_book(&mut app, first, count);
    (app, first, second, layouts)
}

/// Read one tab now, as the frame's upkeep does for the active one.
fn observe_tab(app: &mut QuantickApp, tab: u64) {
    quantick_workspace::book_upkeep::observe_tab(&mut app.workspace_calls(), tab);
}

fn edit_split(app: &mut QuantickApp, tab: u64, fraction: f32) {
    app.runtime
        .tabs
        .by_id_mut(tab)
        .expect("an open tab")
        .canvas
        .split_fraction = fraction;
    observe_tab(app, tab);
}

/// Real frames: `frame::process` carries the book's upkeep.
fn frames(app: &mut QuantickApp, count: usize) {
    let ctx = egui::Context::default();
    for _ in 0..count {
        run_frame(app, &ctx);
    }
}

fn ema() -> quantick_workspace::indicator_document::SavedIndicator {
    quantick_workspace::indicator_document::SavedIndicator {
        kind: quantick_workspace::indicator_document::SavedKind::native("native.ema"),
        hidden: false,
        mouse_vertical_line: false,
        inputs: Vec::new(),
        plot_styles: Vec::new(),
    }
}

/// A layer the pane at `index` reads, and the state it reads in.
fn some_layer(app: &QuantickApp, tab: u64, index: usize) -> (ChartLayer, bool) {
    let live = live_recipe(&app.runtime, tab).expect("an open tab");
    let (layer, on) = live
        .for_pane(index)
        .1
        .iter()
        .next()
        .map(|(layer, on)| (layer.clone(), *on))
        .expect("the pane reads its layers");
    let layer = crate::pane::registered_layers()
        .layers()
        .iter()
        .copied()
        .find(|known| known.id() == layer)
        .expect("a registered layer");
    (layer, on)
}

fn market(app: &QuantickApp) -> crate::app::title_bar::Market<'_> {
    (&app.runtime, &app.config)
}

/// The switch rows in the window's journal, as kind and payload.
fn workspace_journal(app: &QuantickApp) -> Vec<(String, serde_json::Value)> {
    let ours = [quantick_control_handlers::workspace_book::TAB_WORKSPACE_SET_EVENT_KIND];
    let access = app.control.control_access.as_ref().expect("control access");
    let read = access.journal().read(1, 256, 1 << 20);
    read.events
        .iter()
        .filter(|event| ours.contains(&event.kind.as_str()))
        .map(|event| (event.kind.as_str().to_owned(), event.payload.clone()))
        .collect()
}

/// The window size the trader's desk runs at.
const FULL_HD: egui::Vec2 = egui::vec2(1920.0, 1000.0);

/// The cell's menu on the first frame it is shown.
struct Shown {
    /// The menu's rect and the capsule name's.
    menu: egui::Rect,
    name: egui::Rect,
    /// Each row in view by scene id, with the rect the scene publishes.
    rows: Vec<(String, egui::Rect)>,
}

impl Shown {
    fn row(&self, id: &str) -> Option<egui::Rect> {
        let mut rows = self.rows.iter();
        rows.find(|(row, _)| row == id).map(|(_, rect)| *rect)
    }

    fn listed(&self) -> Vec<egui::Rect> {
        let rows = self
            .rows
            .iter()
            .filter(|(id, _)| id.contains(".workspace."));
        rows.map(|(_, rect)| *rect).collect()
    }
}

/// Frames at full HD until the cell's menu is shown, as the scene reads it.
fn until_shown(app: &mut QuantickApp, ctx: &egui::Context) -> Shown {
    let tab = app.runtime.tabs.active_id();
    for _ in 0..6 {
        run_frame_at(app, ctx, FULL_HD);
        assert!(app.chrome.window_menu.tab_workspace.chip_menu_on(tab));
        let drawn = &app.chrome.window_menu.cell_rows;
        let Some(((menu_row, menu), rows)) = drawn.split_first() else {
            continue;
        };
        assert_eq!(menu_row.scene_id(), "workspace_menu");
        let rows = rows.iter().map(|(row, rect)| (row.scene_id(), *rect));
        let name = (app.chrome.toolbar_controls.iter())
            .find(|control| control.id == "toolbar.capsule.workspace")
            .expect("the capsule's name")
            .rect;
        let rows = rows.collect();
        return Shown {
            menu: *menu,
            name,
            rows,
        };
    }
    panic!("the menu was never shown");
}

/// Open the cell's menu and run it to its first shown frame.
fn open_cell_menu(app: &mut QuantickApp, ctx: &egui::Context) -> Shown {
    let tab = app.runtime.tabs.active_id();
    app.chrome.window_menu.tab_workspace.toggle_chip_menu(tab);
    until_shown(app, ctx)
}

/// Workspaces `Desk 01`.. on the first tab until the book holds `count`.
fn fill_book(app: &mut QuantickApp, tab: u64, count: usize) {
    let book = app.book_mut();
    for n in 1.. {
        if book.list().len() >= count {
            break;
        }
        book.create(tab, &format!("Desk {n:02}"))
            .expect("a fresh name");
    }
}

/// How many area states egui keeps in `ctx`'s memory.
fn stored_areas(ctx: &egui::Context) -> usize {
    let areas = ctx.memory(|memory| format!("{:?}", memory.areas()));
    areas.matches("AreaState").count()
}

/// Workspaces named `Flow Mini Index Morning Desk NN` until the book holds `count`.
fn fill_named(app: &mut QuantickApp, tab: u64, count: usize) {
    let book = app.book_mut();
    for n in 1.. {
        if book.list().len() >= count {
            break;
        }
        book.create(tab, &format!("Flow Mini Index Morning Desk {n:02}"))
            .expect("a fresh name");
    }
}

/// The model's height for the menu `shown` hangs, with `workspaces` rows.
fn model_height(shown: &Shown, workspaces: usize) -> f32 {
    use quantick_session::workspace_menu::{MenuBounds, chip_menu_layout};
    let at = |r: egui::Rect| MenuBounds::new(r.left(), r.top(), r.right(), r.bottom());
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, FULL_HD);
    chip_menu_layout(at(screen), at(shown.name), workspaces, workspaces).height
}

/// Open the `?` menu and its Workspace submenu at the test window's size:
/// the menu's rect, the submenu's and the last frame painted.
fn open_workspace_submenu(
    app: &mut QuantickApp,
    ctx: &egui::Context,
) -> (egui::Rect, egui::Rect, egui::FullOutput) {
    use quantick_control_handlers::wire::window_menu::KEBAB_CONTROL;
    run_frame(app, ctx);
    let kebab = app.chrome.title_bar.control_rect(KEBAB_CONTROL).unwrap();
    click_sized(app, ctx, TEST_WINDOW, kebab.center());
    let output = run_frame(app, ctx);
    let row = painted_text_center(&output, "Workspace").expect("the Workspace row");
    click_sized(app, ctx, TEST_WINDOW, row);
    run_frame(app, ctx);
    let output = run_frame(app, ctx);
    let pane = |level: usize| {
        let id = egui::Id::unique(("window_menu_pane", level));
        ctx.memory(|memory| memory.area_rect(id)).expect("a pane")
    };
    (pane(0), pane(1), output)
}

/// Texts `output` painted that start with `prefix`, each with whether it
/// was cut short and where it was painted.
fn painted_rows(output: &egui::FullOutput, prefix: &str) -> Vec<(String, bool, egui::Rect)> {
    type Found = Vec<(String, bool, egui::Rect)>;
    fn walk(shape: &egui::Shape, prefix: &str, found: &mut Found) {
        match shape {
            egui::Shape::Text(text) if text.galley.text().starts_with(prefix) => {
                let at = text.visual_bounding_rect();
                found.push((text.galley.text().to_owned(), text.galley.elided, at));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, prefix, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, prefix, &mut found);
    }
    found
}

/// The panes' drawings on the active tab, all told.
fn drawings(app: &QuantickApp) -> usize {
    let panes = app.active_tab().panes();
    panes.map(|(pane, _)| pane.drawings.items().len()).sum()
}

/// The shapes `output` paints in `colour` inside `within`, one surface's
/// rectangle: rect fills (also while a menu fades in, its opacity aside),
/// rect edges and text.
fn painted_in(output: &egui::FullOutput, colour: egui::Color32, within: egui::Rect) -> [usize; 3] {
    fn walk(
        shape: &egui::Shape,
        colour: egui::Color32,
        within: egui::Rect,
        found: &mut [usize; 3],
    ) {
        // Premultiplied by the fade's alpha: each channel back over it.
        let near =
            |c: u8, want: u8, a: u8| (u32::from(c) * 255 / u32::from(a)).abs_diff(want.into()) <= 2;
        let faded = |fill: egui::Color32| {
            let a = fill.a();
            a > 0
                && near(fill.r(), colour.r(), a)
                && near(fill.g(), colour.g(), a)
                && near(fill.b(), colour.b(), a)
        };
        let inside = |at: egui::Rect| within.expand(1.0).contains_rect(at);
        match shape {
            egui::Shape::Rect(rect) if inside(rect.rect) => {
                found[0] += usize::from(faded(rect.fill));
                found[1] += usize::from(rect.stroke.color == colour);
            }
            egui::Shape::Text(text) if inside(text.visual_bounding_rect()) => {
                found[2] += usize::from(text.fallback_color == colour);
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, colour, within, found)),
            _ => {}
        }
    }
    let mut found = [0; 3];
    for clipped in &output.shapes {
        walk(&clipped.shape, colour, within, &mut found);
    }
    found
}

/// The rectangles of the open tab `tab` and of the capsule, as last drawn.
fn tab_and_capsule(app: &QuantickApp, tab: u64) -> (egui::Rect, egui::Rect) {
    let strip = &app.chrome.title_bar.strip.tab_ids;
    let open = strip
        .iter()
        .find(|(id, ..)| *id == tab)
        .expect("the open tab")
        .1;
    let capsule = app.chrome.capsule;
    (open, capsule.miniature.union(capsule.name))
}

/// `colour` as the window paints it on `ctx`'s theme.
fn resolved(
    ctx: &egui::Context,
    colour: quantick_stores::workspaces::WorkspaceColour,
) -> egui::Color32 {
    let [r, g, b] = colour.rgb(crate::theme::get(ctx).resolved.dark);
    egui::Color32::from_rgb(r, g, b)
}

/// The fill painted last at `at`, clip included: what the eye sees there.
fn top_fill_at(output: &egui::FullOutput, at: egui::Pos2) -> Option<egui::Color32> {
    fn walk(
        shape: &egui::Shape,
        clip: egui::Rect,
        at: egui::Pos2,
        top: &mut Option<egui::Color32>,
    ) {
        match shape {
            egui::Shape::Rect(rect)
                if rect.fill.a() > 0 && rect.rect.contains(at) && clip.contains(at) =>
            {
                *top = Some(rect.fill);
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, clip, at, top)),
            _ => {}
        }
    }
    let mut top = None;
    for clipped in &output.shapes {
        walk(&clipped.shape, clipped.clip_rect, at, &mut top);
    }
    top
}

/// Frames at full HD until the open menu's drawn row `id` shows; its rect.
fn drawn_row(app: &mut QuantickApp, ctx: &egui::Context, id: &str) -> egui::Rect {
    for _ in 0..6 {
        run_frame_at(app, ctx, FULL_HD);
        let rows = &app.chrome.window_menu.cell_rows;
        if let Some((_, rect)) = rows.iter().find(|(row, _)| row.scene_id() == id) {
            return *rect;
        }
    }
    panic!("{id} was never drawn");
}

/// Tab 1 on a new `Scalp` beside `Default` (Slate), its menu's
/// palette popover staged on `face`.
fn popover_on(face: &str) -> (QuantickApp, egui::Context, crate::scratch::ScratchFile) {
    let (mut app, first, _, layouts) = desk_of("colour-popover", 0);
    app.book_mut().create(first, "Scalp").unwrap();
    app.book_mut()
        .create_recipe("Swing", Some(preset(3)), Default::default())
        .unwrap();
    let staged = app.chrome.window_menu.tab_workspace.stage(first, face);
    assert!(staged, "{face}");
    (app, egui::Context::default(), layouts)
}

fn preset(index: u8) -> quantick_stores::workspaces::WorkspaceColour {
    quantick_stores::workspaces::WorkspaceColour::preset(index).unwrap()
}

/// The active tab's canvas as the trader sees it: the preset it draws, the
/// panes it holds, and what `canvas.layout.picker` reads.
fn canvas_read(app: &mut QuantickApp) -> (Option<&'static str>, usize, Option<String>) {
    use crate::control::ActionOrigin;
    let canvas = &app.active_tab().canvas.state;
    let (preset, panes) = (
        canvas.preset().map(|preset| preset.id),
        canvas.panes().len(),
    );
    let input = serde_json::json!({});
    let picker = app.control_action("canvas.layout.picker", 1, ActionOrigin::Human, input);
    let current = picker.expect("the picker reads")["current_id"]
        .as_str()
        .map(str::to_owned);
    (preset, panes, current)
}

const THREE_PANES: [PaneSide; 3] = [PaneSide::Flow, PaneSide::Time(0), PaneSide::Time(1)];

/// How many indicators each of the active tab's three panes shows.
fn three_counts(app: &mut QuantickApp) -> [usize; 3] {
    settle_indicators(app);
    THREE_PANES.map(|side| app.active_tab().pane(side).indicators.all().len())
}

/// The copy every one of the active tab's three panes holds: one, or a panic.
fn one_copy(app: &QuantickApp) -> quantick_workspace::layout_document::LayoutId {
    let held = THREE_PANES.map(|side| app.active_tab().pane(side).layout_id().expect("seeded"));
    assert!(held.iter().all(|id| *id == held[0]), "one copy: {held:?}");
    held[0]
}

/// Bring `saved` back as the whole desk, as a launch reads it: on a market no
/// open tab shows, so its panes open fresh on the layouts it names.
fn restore_desk(
    app: &mut QuantickApp,
    mut saved: quantick_workspace::arrangement_document::SavedTab,
    symbol: &str,
) {
    symbol.clone_into(&mut saved.symbol);
    let config = app.config.clone();
    let desk = ui_state::Workspace::new(true, None, 0, vec![saved], None);
    app.arrangement_adapter()
        .restore_workspace(ui_state::restore(
            desk,
            &config,
            crate::pane::clamp_pane_fraction,
        ));
    frames(app, 4);
}
