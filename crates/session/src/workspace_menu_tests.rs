use super::*;

fn managing() -> ManageDialog {
    let mut state = WorkspaceMenuState::default();
    state.open_manage(7);
    state.manage.expect("opened")
}

#[test]
fn a_second_click_on_another_name_only_moves_the_arm() {
    let mut dialog = managing();
    dialog.click_delete("Scalp");
    assert_eq!(dialog.click_delete("Tape"), DeleteClick::Armed);
    assert_eq!(dialog.armed.as_deref(), Some("Tape"));
}

#[test]
fn a_capture_stages_each_workspace_surface_and_refuses_the_rest() {
    let mut state = WorkspaceMenuState::default();
    assert!(state.stage(7, "cell"));
    assert!(state.chip_menu_on(7));
    assert!(state.stage(7, "manage:delete=Scalp"));
    assert_eq!(
        state.manage.as_ref().unwrap().armed.as_deref(),
        Some("Scalp")
    );
    assert!(state.stage(7, "manage:rename=Scalp"));
    let manage = state.manage.as_ref().unwrap();
    assert_eq!(manage.rename.as_ref().unwrap().from, "Scalp", "inline");
    assert!(state.stage(7, "save_as"));
    assert_eq!(
        state.dialog.as_ref().unwrap().mode,
        NameDialogMode::SaveAsNew
    );
    assert!(state.stage(7, "new"));
    assert_eq!(state.dialog.as_ref().unwrap().mode, NameDialogMode::New);
    assert!(state.stage(7, "save_as:custom=#5DBDEB"));
    let custom = &state.dialog.as_ref().unwrap().palette;
    assert!(custom.custom && custom.hex == "#5DBDEB");
    assert!(!WorkspaceMenuState::default().stage(7, "save_as:paint=1"));
    let mut fresh = WorkspaceMenuState::default();
    assert!(!fresh.stage(7, "manage:drop=Scalp"));
    assert!(!fresh.stage(7, "file"));
    assert_eq!(fresh, WorkspaceMenuState::default(), "nothing opened");
}

#[test]
fn reopening_the_manage_dialog_disarms_the_delete() {
    let mut state = WorkspaceMenuState::default();
    state.open_manage(7);
    if let Some(dialog) = &mut state.manage {
        dialog.click_delete("Scalp");
    }
    state.close_manage();
    assert_eq!(state.manage, None);
    state.open_manage(7);
    assert_eq!(state.manage.expect("opened").armed, None);
}

#[test]
fn the_menu_belongs_to_the_tab_whose_cell_opened_it() {
    let mut state = WorkspaceMenuState::default();
    state.toggle_chip_menu(7);
    assert!(state.chip_menu_on(7));
    assert!(!state.chip_menu_on(8), "another window's tab");
    state.toggle_chip_menu(8);
    assert!(state.chip_menu_on(8), "the other cell moves it");
    state.toggle_chip_menu(8);
    assert_eq!(state.chip_menu, None, "the same cell closes it");
}

#[test]
fn a_menu_whose_tab_leaves_the_screen_closes_and_another_windows_stays() {
    let mut state = WorkspaceMenuState::default();
    state.toggle_chip_menu(7);
    state.follow_window(Some(9), &[9]);
    assert!(state.chip_menu_on(7), "tab 7 lives in another window");
    state.follow_window(Some(7), &[7, 8]);
    assert!(state.chip_menu_on(7), "still presented");
    state.follow_window(Some(8), &[7, 8]);
    assert_eq!(state.chip_menu, None, "its window moved to tab 8");
    state.toggle_chip_menu(7);
    state.follow_window(None, &[7, 8]);
    assert_eq!(state.chip_menu, None, "Home shows no cell");
}

#[test]
fn the_cell_opens_only_where_it_stands() {
    let mut state = WorkspaceMenuState::default();
    assert!(!state.follow_cell(7, false, &[7], true), "Home");
    assert!(state.follow_cell(7, true, &[7], true));
    assert!(state.follow_cell(7, true, &[7], false), "stays open");
    assert!(!state.follow_cell(7, true, &[7], true), "a second press");
}

#[test]
fn new_workspace_asks_an_empty_name_and_esc_leaves_no_dialog() {
    let mut state = WorkspaceMenuState::default();
    state.open_new(7);
    let dialog = state.dialog.as_ref().unwrap();
    assert_eq!(dialog.mode, NameDialogMode::New);
    assert!(dialog.name.is_empty());
    assert!(dialog.wants_focus);
    state.close_dialog();
    assert_eq!(state.dialog, None);
}

#[test]
fn a_refusal_keeps_the_dialog_the_name_typed_and_the_focus() {
    let mut state = WorkspaceMenuState::default();
    state.open_save_as(7);
    let dialog = state.dialog.as_mut().unwrap();
    dialog.name = "Scalp".to_owned();
    dialog.wants_focus = false;
    state.refuse("a workspace is already called Scalp".to_owned());
    let dialog = state.dialog.as_ref().unwrap();
    assert_eq!(dialog.name, "Scalp");
    assert!(dialog.refusal.is_some());
    assert!(dialog.wants_focus, "the field takes the keyboard back");
}

#[test]
fn rename_opens_on_the_current_name() {
    let mut state = WorkspaceMenuState::default();
    state.open_rename(7, "Scalp");
    let dialog = state.dialog.as_ref().unwrap();
    assert_eq!((dialog.tab, dialog.name.as_str()), (7, "Scalp"));
    assert_eq!(
        dialog.mode,
        NameDialogMode::Rename {
            from: "Scalp".to_owned()
        }
    );
}

/// Row, separator and frame heights close to what the menu's style draws.
const METRICS: MenuMetrics = MenuMetrics {
    row_pt: 24.0,
    separator_pt: 9.0,
    frame_pt: 14.0,
};

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> MenuBounds {
    MenuBounds {
        left,
        top,
        right,
        bottom,
    }
}

/// The capsule's name on a 1920x1000 window's toolbar.
fn capsule() -> MenuBounds {
    rect(900.0, 40.0, 1000.0, 66.0)
}

fn full_hd() -> MenuBounds {
    rect(0.0, 0.0, 1920.0, 1000.0)
}

fn opened() -> WorkspaceMenuState {
    let mut state = WorkspaceMenuState::default();
    state.toggle_chip_menu(7);
    state
}

/// Designer B's whole menu at nine workspaces: 81 + 24 + 310 + 65 + 2.
#[test]
fn nine_workspaces_make_the_mock_s_482_point_menu() {
    let layout = chip_menu_layout(full_hd(), capsule(), 9, 9);
    assert_eq!(layout.width, CHIP_MENU_WIDTH_PT);
    assert_eq!(CHIP_MENU_WIDTH_PT, 320.0);
    assert!(!layout.filter, "no filter below thirteen");
    assert!(!layout.scrolls, "nine rows show whole");
    assert_eq!(layout.list_height, 310.0);
    assert_eq!(layout.height, 482.0);
}

/// Thirty workspaces: 81 + 24 + 28 + 323 + 65 + 2, nine and a half rows
/// in view so the cut row says more below.
#[test]
fn thirty_workspaces_make_the_mock_s_523_point_menu_showing_nine_and_a_half_rows() {
    let layout = chip_menu_layout(full_hd(), capsule(), 30, 30);
    assert!(layout.filter && layout.scrolls);
    assert_eq!(layout.list_height, 323.0);
    assert_eq!(layout.list_height / CHIP_MENU_ROW_PT, 9.5);
    assert_eq!(layout.height, 523.0);
}

#[test]
fn one_workspace_makes_a_short_menu() {
    let layout = chip_menu_layout(full_hd(), capsule(), 1, 1);
    assert!(!layout.filter && !layout.scrolls);
    assert_eq!(layout.list_height, CHIP_MENU_ROW_PT + CHIP_MENU_LIST_PAD_PT);
    assert_eq!(layout.height, 81.0 + 24.0 + 38.0 + 65.0 + 2.0);
}

#[test]
fn the_filter_shows_from_thirteen_workspaces_and_stays_while_it_narrows() {
    assert_eq!(CHIP_MENU_FILTER_FROM, 13);
    assert!(!chip_menu_layout(full_hd(), capsule(), 12, 12).filter);
    let thirteen = chip_menu_layout(full_hd(), capsule(), 13, 13);
    assert!(thirteen.filter && thirteen.scrolls);
    let narrowed = chip_menu_layout(full_hd(), capsule(), 13, 2);
    assert!(narrowed.filter, "the field stays while it narrows");
    assert!(!narrowed.scrolls);
    let two = 2.0 * CHIP_MENU_ROW_PT + CHIP_MENU_LIST_PAD_PT;
    assert_eq!(narrowed.list_height, two);
}

#[test]
fn a_short_window_ends_the_menu_eight_points_above_its_edge() {
    let screen = rect(0.0, 0.0, 1280.0, 560.0);
    let layout = chip_menu_layout(screen, capsule(), 30, 30);
    let top = capsule().bottom + CHIP_MENU_DROP_PT;
    assert_eq!(layout.height, screen.bottom - CHIP_MENU_EDGE_PT - top);
    assert!(layout.list_height < CHIP_MENU_LIST_MAX_PT && layout.scrolls);
}

#[test]
fn a_tiny_window_keeps_three_rows_and_overruns() {
    let screen = rect(0.0, 0.0, 640.0, 360.0);
    let layout = chip_menu_layout(screen, capsule(), 40, 40);
    let three = CHIP_MENU_MIN_LIST_ROWS as f32 * CHIP_MENU_ROW_PT + CHIP_MENU_LIST_PAD_PT;
    assert_eq!(layout.list_height, three);
    let room = screen.bottom - CHIP_MENU_EDGE_PT - capsule().bottom - CHIP_MENU_DROP_PT;
    assert!(layout.height > room, "the window pushes the menu up");
}

#[test]
fn a_narrow_window_narrows_the_menu_and_an_offset_one_measures_from_its_edges() {
    let narrow = chip_menu_layout(rect(0.0, 0.0, 300.0, 1000.0), capsule(), 9, 9);
    assert_eq!(narrow.width, 300.0 - 2.0 * CHIP_MENU_EDGE_PT);
    let shifted = chip_menu_layout(
        rect(100.0, 200.0, 2020.0, 1200.0),
        rect(1000.0, 240.0, 1100.0, 266.0),
        40,
        40,
    );
    assert_eq!(shifted, chip_menu_layout(full_hd(), capsule(), 40, 40));
}

/// On open the list scrolls so the current row is in view, once.
#[test]
fn opening_scrolls_the_current_row_into_view_once() {
    let mut state = opened();
    let view = CHIP_MENU_LIST_MAX_PT;
    let offset = state.reveal(Some(29), view).expect("the opening reveals");
    let top = 29.0 * CHIP_MENU_ROW_PT;
    assert!(top >= offset, "{offset}");
    assert!(top + CHIP_MENU_ROW_PT <= offset + view - CHIP_MENU_LIST_PAD_PT);
    assert_eq!(state.reveal(Some(29), view), None, "only the opening");
    let mut state = opened();
    assert_eq!(state.reveal(Some(0), view), Some(0.0), "the top needs none");
}

#[test]
fn up_and_down_move_the_focus_from_the_current_row_and_stop_at_the_ends() {
    let mut state = opened();
    state.move_focus(true, 9, Some(3));
    assert_eq!(state.focus, Some(4));
    state.move_focus(false, 9, Some(3));
    state.move_focus(false, 9, Some(3));
    assert_eq!(state.focus, Some(2));
    for _ in 0..20 {
        state.move_focus(false, 9, Some(3));
    }
    assert_eq!(state.focus, Some(0));
    for _ in 0..20 {
        state.move_focus(true, 9, Some(3));
    }
    assert_eq!(state.focus, Some(8));
    assert_eq!(state.enter(9), Some(8), "Enter takes the focused row");
    assert_eq!(state.enter(5), None, "a row the list no longer holds");
    let mut fresh = opened();
    fresh.move_focus(true, 9, None);
    assert_eq!(fresh.focus, Some(0));
    let mut fresh = opened();
    fresh.move_focus(false, 9, None);
    assert_eq!(fresh.focus, Some(8));
    assert_eq!(opened().enter(9), None, "no focus, nothing to take");
    let mut empty = opened();
    empty.move_focus(true, 0, None);
    assert_eq!(empty.focus, None);
}

/// One frame's keys: Down moves from the tab's row, Enter takes the
/// focus; Enter with no focus takes nothing.
#[test]
fn a_frame_s_down_then_enter_take_the_next_row() {
    let mut state = opened();
    assert_eq!(state.keys([false, false, true], 9, Some(3)), None);
    assert_eq!(state.keys([true, false, false], 9, Some(3)), None);
    assert_eq!(state.keys([false, false, true], 9, Some(3)), Some(4));
    assert_eq!(state.keys([false, true, true], 9, Some(3)), Some(3));
}

/// A focus moved out of view scrolls the list to it.
#[test]
fn a_moved_focus_is_scrolled_into_view() {
    let mut state = opened();
    let view = CHIP_MENU_LIST_MAX_PT;
    state.reveal(Some(0), view);
    state.move_focus(false, 30, None);
    assert_eq!(state.focus, Some(29), "Up from no row is the last");
    let offset = state.reveal(Some(0), view).expect("the focus moved");
    let top = 29.0 * CHIP_MENU_ROW_PT;
    assert!(top >= offset && top + CHIP_MENU_ROW_PT <= offset + view);
}

#[test]
fn the_filter_matches_any_part_of_a_name_whatever_its_case() {
    assert!(filter_matches("", "Scalp"));
    assert!(filter_matches("  ", "Scalp"));
    assert!(filter_matches("calp", "Scalp"));
    assert!(filter_matches("SCA", "Scalp"));
    assert!(filter_matches(" scalp ", "Scalp"));
    assert!(!filter_matches("tape", "Scalp"));
}

#[test]
fn from_the_filter_enter_takes_the_first_match_and_down_steps_onto_it() {
    let mut state = opened();
    state.filter = "desk".to_owned();
    state.filter_changed();
    assert_eq!(state.focus, None, "the field keeps the focus");
    assert_eq!(state.enter(5), Some(0), "Enter takes the first match");
    assert_eq!(state.enter(0), None, "no match, nothing taken");
    state.move_focus(true, 5, Some(3));
    assert_eq!(state.focus, Some(0), "Down steps onto the first match");
    state.move_focus(true, 5, Some(3));
    assert_eq!(state.focus, Some(1));
    state.filter.clear();
    state.filter_changed();
    assert_eq!((state.focus, state.enter(5)), (None, None));
}

/// The list draws at whole points however it was scrolled, and its
/// height is whole in any window.
#[test]
fn the_list_lands_on_whole_points() {
    let mut state = opened();
    for offset in [0.0, 12.4, 33.5, 140.5, 701.75] {
        state.scrolled(offset);
        let drawn = state.offset(None, CHIP_MENU_LIST_MAX_PT, false);
        assert_eq!(drawn, drawn.round(), "{offset}");
    }
    let mut state = opened();
    assert_eq!(
        state.offset(Some(29), CHIP_MENU_LIST_MAX_PT, false),
        0.0,
        "unseen"
    );
    let revealed = state.offset(Some(29), 300.5, true);
    assert_eq!(revealed, revealed.round());
    for bottom in [777.5, 560.25, 999.9] {
        let screen = rect(0.0, 0.0, 1280.5, bottom);
        let layout = chip_menu_layout(screen, rect(900.0, 40.0, 1000.0, 66.5), 30, 30);
        assert_eq!(layout.list_height, layout.list_height.round(), "{bottom}");
        assert_eq!(layout.height, layout.height.round(), "{bottom}");
        assert_eq!(layout.width, layout.width.round());
    }
}

#[test]
fn reopening_forgets_the_filter_the_focus_and_the_scroll() {
    let mut state = opened();
    state.filter = "desk".to_owned();
    state.filter_changed();
    state.scrolled(120.0);
    state.toggle_chip_menu(7);
    state.toggle_chip_menu(7);
    assert!(state.filter.is_empty());
    assert_eq!((state.focus, state.scroll), (None, 0.0));
    assert!(
        state.reveal(Some(0), 100.0).is_some(),
        "a new opening reveals"
    );
}

#[test]
fn the_style_s_heights_become_rows_separators_and_a_frame() {
    let metrics = MenuMetrics::of(20.0, 4.0, 12.0);
    assert_eq!(metrics.row_pt, 24.0);
    assert_eq!(metrics.separator_pt, CHIP_MENU_SEPARATOR_PT + 4.0);
    assert_eq!(metrics.frame_pt, 12.0);
    assert_eq!(
        MenuBounds::new(1.0, 2.0, 3.0, 4.0),
        rect(1.0, 2.0, 3.0, 4.0)
    );
}

#[test]
fn the_window_menu_list_shows_twelve_rows_at_most() {
    assert_eq!(list_cap(9, METRICS), f32::INFINITY, "nine show whole");
    assert_eq!(list_cap(12, METRICS), f32::INFINITY);
    let twelve = CHIP_MENU_MAX_LIST_ROWS as f32 * METRICS.row_pt;
    assert_eq!(list_cap(30, METRICS), twelve);
}
