#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use super::*;
use std::collections::BTreeSet;

use crate::windows::{self, WINDOWS};

/// The rows and windows under `items`, and how deep the submenus go.
fn walk(
    items: &[Item],
    depth: usize,
    found: &mut (Vec<RowId>, Vec<&'static str>),
    deepest: &mut usize,
) {
    *deepest = (*deepest).max(depth);
    for item in items {
        match item {
            Item::Row(id) => found.0.push(*id),
            Item::Windows(section) => {
                found
                    .1
                    .extend(windows::in_section(WINDOWS, *section).map(|w| w.id));
            }
            Item::Submenu(id) => walk(submenu(*id).1, depth + 1, found, deepest),
            Item::Live(_) | Item::Caption(_) | Item::Separator => {}
        }
    }
}

#[test]
fn the_window_menu_puts_manage_right_after_new() {
    let manage = row_of(RowId::ManageWorkspaces);
    assert_eq!(
        (manage.label, manage.behaviour),
        ("Manage workspaces\u{2026}", "workspace.manage")
    );
    let (_, workspace) = submenu(SubmenuId::Workspace);
    let rows: Vec<_> = workspace
        .iter()
        .filter_map(|item| match item {
            Item::Row(id) => Some(*id),
            _ => None,
        })
        .collect();
    assert!(
        rows.windows(2)
            .any(|pair| pair == [RowId::WorkspaceNew, RowId::ManageWorkspaces]),
        "the window menu's workspace rows put Manage right after New too"
    );
    let new = row_of(RowId::WorkspaceNew);
    assert_eq!(
        (new.label, new.behaviour),
        ("New workspace\u{2026}", "workspace.new")
    );
}

#[test]
fn every_row_is_reachable_and_submenus_stop_at_two_levels() {
    let (mut found, mut deepest) = ((Vec::new(), Vec::new()), 0);
    walk(ROOT, 0, &mut found, &mut deepest);
    let (rows, opened) = found;
    let about = (opened.iter())
        .filter(|id| **id == windows::ABOUT_WORKSPACES)
        .count();
    assert_eq!(about, 2, "at the end of Workspace and again under Help");
    let reachable: BTreeSet<_> = rows.into_iter().collect();
    let declared: BTreeSet<_> = ROWS.iter().map(|row| row.id).collect();
    assert_eq!(reachable, declared);
    let listed: BTreeSet<_> = opened.into_iter().collect();
    assert_eq!(listed.len(), WINDOWS.len(), "every window has a row");
    assert_eq!(declared.len(), ROWS.len(), "one row per id");
    assert_eq!(deepest, 2);
}

#[test]
fn the_root_groups_read_in_the_order_of_the_brief() {
    let labels: Vec<_> = ROOT
        .iter()
        .flat_map(|item| match item {
            Item::Row(id) => vec![row_of(*id).label_when_on.unwrap_or(row_of(*id).label)],
            Item::Submenu(id) => vec![submenu(*id).0],
            Item::Windows(section) => (windows::in_section(WINDOWS, *section))
                .map(|window| window.label)
                .collect(),
            Item::Separator => vec!["-"],
            Item::Live(_) | Item::Caption(_) => unreachable!("the root has neither"),
        })
        .collect();
    assert_eq!(
        labels,
        [
            "Save to workspace",
            "Save desk",
            "Hide panels",
            "Alerts…",
            "Market Replay…",
            "Close Replay",
            "-",
            "Workspace",
            "Panels",
            "Desk",
            "-",
            "Command palette…",
            "Settings…",
            "Help",
        ]
    );
}

#[test]
fn the_legend_row_names_the_chart_only_while_two_are_open() {
    assert_eq!(legend_label(true, None), "Show indicator legend");
    assert_eq!(
        legend_label(false, Some("Flow")),
        "Collapse indicator legend (Flow)"
    );
}

#[test]
fn about_workspaces_reads_the_four_paragraphs_verbatim() {
    assert_eq!(
        ABOUT_WORKSPACES,
        [
            "A workspace is a saved way of reading a market: which charts the tab shows (Flow, Time or both), the context panes, the indicators on each pane, the layer toggles and the footprint style. Keep one per kind of strategy and switch the tab between them: Scalp for the open, Tape for a quiet range, Swing for the daily picture.",
            "Every tab is one market and uses one workspace; a new tab opens on Default. Any number of tabs can share a workspace. With auto save on, an edit is written into the workspace a second later and the other tabs on it follow. With it off, the tab holds its edits, marked (•), until you choose Save, and closing the tab asks first.",
            "Drawings, anchored studies, pane timeframes, bar size and the paper position belong to the market, never to the workspace: switching WINV26 from Scalp to Tape keeps its levels.",
            "Deleting a workspace moves the tabs on it to Default. A tab with unsaved edits keeps them, marked Default •, so nothing is lost. Default cannot be deleted.",
        ]
    );
}

#[test]
fn the_save_words_name_the_tab_and_the_tabs_it_changes() {
    assert_eq!(save_to_label("WINV26", "Scalp"), "Save WINV26 to Scalp");
    assert_eq!(save_to_hover(&[]), "No other tab changes");
    let tabs = ["BTCUSDT".to_owned(), "WDOV26".to_owned()];
    assert_eq!(save_to_hover(&tabs), "Also changes BTCUSDT, WDOV26");
    assert_eq!(
        saved_toast("Scalp", &tabs),
        "Saved to Scalp; BTCUSDT, WDOV26 changed"
    );
}

#[test]
fn the_manage_words_follow_the_mock() {
    let two = ["WIN$N".to_owned(), "WDO$N".to_owned()];
    assert_eq!(
        delete_armed_label("Scalp", &two, &[]),
        "Delete Scalp? WIN$N and WDO$N go back to Default."
    );
    assert_eq!(
        delete_armed_label("Scalp", &two[..1], &[]),
        "Delete Scalp? WIN$N goes back to Default."
    );
    assert_eq!(
        delete_armed_label("Scalp", &[], &[]),
        "Delete Scalp? No tab uses it."
    );
    assert_eq!(
        deleted_row_label("Scalp", &two, &[]),
        "Scalp deleted \u{b7} WIN$N and WDO$N back on Default"
    );
    assert_eq!(deleted_row_label("Tape", &[], &[]), "Tape deleted");
    assert_eq!(
        undone_label("Scalp", Some("Orchid")),
        "Scalp is back as Orchid"
    );
    assert_eq!(colour_caption("Petrol"), "Colour \u{b7} Petrol");
    let three = ["A".to_owned(), "B".to_owned(), "C".to_owned()];
    assert_eq!(tab_names_hover(&three), "A, B, C");
    assert_eq!(listed(&three), "A, B and C");
}

/// The confirmation, the Undo row and the toast name the same tabs the
/// same way: which go back to Default, which keep their edits there.
#[test]
fn the_confirmation_row_and_toast_agree_on_each_tab() {
    let (adopted, kept) = (["ETHUSDT".to_owned()], ["SOLUSDT".to_owned()]);
    assert_eq!(
        delete_armed_label("Scalp", &adopted, &kept),
        "Delete Scalp? ETHUSDT goes back to Default; SOLUSDT keeps its edits there."
    );
    assert_eq!(
        deleted_row_label("Scalp", &adopted, &kept),
        "Scalp deleted \u{b7} ETHUSDT back on Default \u{b7} SOLUSDT keeps its edits"
    );
    assert_eq!(
        deleted_toast("Scalp", &adopted, &kept),
        "Deleted Scalp; ETHUSDT moved to Default; SOLUSDT keeps its edits as Default \u{2022}"
    );
    let both = ["A".to_owned(), "B".to_owned()];
    assert_eq!(
        delete_armed_label("Tape", &[], &both),
        "Delete Tape? A and B keep their edits on Default."
    );
    assert_eq!(
        deleted_row_label("Tape", &[], &both),
        "Tape deleted \u{b7} A and B keep their edits"
    );
}

#[test]
fn a_delete_says_what_became_of_each_tab() {
    let (moved, kept) = (["BTCUSDT".to_owned()], ["WDOV26".to_owned()]);
    assert_eq!(
        deleted_toast("Scalp", &moved, &kept),
        "Deleted Scalp; BTCUSDT moved to Default; WDOV26 keeps its edits as Default \u{2022}"
    );
    let kept = ["WINV26".to_owned(), "WDOV26".to_owned()];
    assert_eq!(
        deleted_toast("Scalp", &[], &kept),
        "Deleted Scalp; WINV26, WDOV26 keep their edits as Default \u{2022}"
    );
    assert_eq!(deleted_toast("Scalp", &[], &[]), "Deleted Scalp");
}

#[test]
fn the_panel_rows_open_their_section_only_on_a_shown_flow_pane() {
    assert_eq!(panel_section_of(RowId::DockL2), Some(PanelSection::L2));
    assert_eq!(
        panel_section_of(RowId::DockBubbles),
        Some(PanelSection::Bubbles)
    );
    assert_eq!(panel_section_of(RowId::DockSession), None);
    assert_eq!(panel_row_blocked(true, true), None);
    assert_eq!(panel_row_blocked(false, true), Some(HOME_SHOWN_HOVER));
    assert_eq!(panel_row_blocked(false, false), Some(HOME_SHOWN_HOVER));
    assert_eq!(
        panel_row_blocked(true, false),
        Some("No flow pane on screen")
    );
}

#[test]
fn a_panel_row_reads_selected_while_the_open_panel_shows_its_section() {
    let (mut panel, mut folds) = (OrderFlowPanel::default(), AssetFolds::default());
    let l2 = PanelSection::L2;
    assert!(!panel_row_selected(&panel, &folds, "BTCUSDT", l2), "closed");
    panel.open_on(Some(l2));
    panel.take_request("BTCUSDT", &mut folds);
    assert!(panel_row_selected(&panel, &folds, "BTCUSDT", l2));
    let bubbles = PanelSection::Bubbles;
    assert!(!panel_row_selected(&panel, &folds, "BTCUSDT", bubbles));
    assert!(
        !panel_row_selected(&panel, &folds, "ETHUSDT", l2),
        "per asset"
    );
    folds.set("BTCUSDT", l2, false);
    assert!(!panel_row_selected(&panel, &folds, "BTCUSDT", l2), "folded");
}

#[test]
fn exit_is_not_a_row() {
    assert!(ROWS.iter().all(|row| !row.label.contains("Exit")));
}

/// The question says what the save does, removals first; where it has nothing
/// to say it names what changed.
#[test]
fn the_close_question_says_what_saving_does() {
    let on = |name: &str, panes: usize| (name.to_owned(), (0..panes).collect::<Vec<_>>());
    let others = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
    let head = "This tab changed its layout since Scalp was last saved";
    for (saving, tail) in [
        (SaveEffects::default(), " (cvd)."),
        (
            SaveEffects {
                removed: vec![on("CVD", 5)],
                ..SaveEffects::default()
            },
            ". Saving removes CVD from 5 panes.",
        ),
        (
            SaveEffects {
                closed_panes: 1,
                opened_panes: 2,
                removed: vec![on("CVD", 5), on("EMA", 1), on("RSI", 5)],
                added: vec![on("Force bar", 1)],
                changed: vec![on("MACD", 2)],
                other: others(&["timeframe"]),
            },
            ". Saving closes 1 pane; removes CVD and RSI from 5 panes, EMA from 1 pane; \
             opens 2 panes; adds Force bar to 1 pane; changes MACD on 2 panes, timeframe.",
        ),
    ] {
        let body = close_prompt_body("Scalp", &["cvd".to_owned()], &saving, &[]);
        assert_eq!(body, format!("{head}{tail}"));
    }
}
