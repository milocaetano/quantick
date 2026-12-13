use super::*;

#[test]
fn reset_removes_manual_defaults_but_preserves_enabled_save_preferences() {
    let mut session = WorkspaceCommitSession::default();
    assert!(!session.reset_keeps(false, false, false));
    assert!(session.reset_keeps(false, false, true));
    session.set_save_on_exit(true);
    assert!(session.reset_keeps(false, false, false));
    let mut saved = Workspace::default();
    saved.auto_save = true;
    saved.window = Some([800.0, 600.0]);
    let cleared = session
        .prepare_edit(
            Some(saved),
            DocumentEdit::ClearStartup { favorites: vec![] },
        )
        .unwrap();
    assert!(cleared.auto_save && cleared.save_on_exit);
    assert!(cleared.window.is_none());
    session.set_save_on_exit(false);
    assert!(!session.reset_keeps(false, false, false));
}

/// Parked tabs leave only by a reset: re-saving a bookmark keeps its own.
#[test]
fn parked_tabs_outlive_a_bookmark_resave_and_end_with_a_reset() {
    let tab = || {
        SavedTab::new(
            "mt5",
            "WINZ26",
            crate::arrangement_document::DeclaredLayout::Flow,
            "tick:50",
        )
    };
    let bookmark = |parked| NamedArrangement {
        name: "b3".into(),
        window: None,
        active_tab: 0,
        tabs: Vec::new(),
        parked,
        chrome: None,
    };
    let mut session = WorkspaceCommitSession::default();
    session.adopt(false, vec![bookmark(vec![tab()])], vec![tab()], Vec::new());
    assert!(session.keep_bookmark(bookmark(Vec::new())));
    assert_eq!(session.bookmarks()[0].parked, vec![tab()]);
    let mut file = Workspace::default().with_parked(vec![tab()]);
    file = session
        .prepare_edit(Some(file), DocumentEdit::ClearStartup { favorites: vec![] })
        .unwrap();
    assert!(
        file.parked.is_empty(),
        "the reset file keeps no startup tab"
    );
    session.finish_reset(true, false);
    assert_eq!(session.parked(), [tab()], "a failed reset keeps them");
    session.finish_reset(true, true);
    assert!(session.parked().is_empty());
}

/// The document carries every standing choice beside the live window.
#[test]
fn the_document_carries_the_standing_choices_beside_the_window() {
    let tab = SavedTab::new(
        "mt5",
        "WINZ26",
        crate::arrangement_document::DeclaredLayout::Flow,
        "tick:50",
    );
    let live = StillDesk {
        tabs: vec![tab.clone()],
        stars: vec!["ray".into()],
        replay_pick: Some("D:/tape".into()),
        replay_day_before: Some(true),
        inspector_position: None,
    };
    let mut session = WorkspaceCommitSession::default();
    session.adopt(
        true,
        Vec::new(),
        vec![tab.clone()],
        vec!["D:/a.qws.toml".into()],
    );
    session.frame(FrameFacts {
        size: Some([800.0, 600.0]),
        closing: false,
    });
    let mut book = WorkspaceBook::default();
    book.set_autosave(true);
    let file = session.document(&live, &book);
    assert_eq!(
        (file.tabs.clone(), file.parked.clone()),
        (vec![tab.clone()], vec![tab])
    );
    assert!(file.save_on_exit && file.auto_save && file.chrome.is_some());
    assert_eq!(file.window, Some([800.0, 600.0]));
    assert_eq!(file.recent_workspaces, ["D:/a.qws.toml"]);
    assert_eq!(file.replay_folder.as_deref(), Some("D:/tape"));
    assert_eq!(file.replay_day_before, Some(true));
    assert_eq!(file.favorite_tools, ["ray"]);
}

/// Each row: what the note says after a save or a reset.
#[test]
fn the_notes_say_what_was_kept() {
    let rows = [
        (
            saved_note(1, true),
            "Workspace saved — quantick opens on 1 chart tab",
        ),
        (
            saved_note(3, true),
            "Workspace saved — quantick opens on 3 chart tabs",
        ),
        (
            saved_note(3, false),
            "Workspace could not be saved — see the log",
        ),
        (
            reset_note(false, 2, true),
            "Workspace could not be reset — see the log",
        ),
        (
            reset_note(true, 0, false),
            "Startup layout reset — the next launch opens on the configured default.",
        ),
        (
            reset_note(true, 1, true),
            "Startup layout reset — the next launch opens on the configured default. 1 saved workspace and the starred tools kept.",
        ),
        (
            reset_note(true, 2, false),
            "Startup layout reset — the next launch opens on the configured default. 2 saved workspaces kept.",
        ),
        (
            reset_note(true, 0, true),
            "Startup layout reset — the next launch opens on the configured default. The starred tools are kept.",
        ),
    ];
    for (row, (note, expected)) in rows.iter().enumerate() {
        assert_eq!(note, expected, "row {row}");
    }
}

#[test]
fn revisiting_a_file_moves_it_up_instead_of_duplicating_it() {
    let mut session = WorkspaceCommitSession::default();
    session.visit("D:/a.qws.toml".into());
    session.visit("D:/b.qws.toml".into());
    session.visit("D:/a.qws.toml".into());
    assert_eq!(session.recent(), vec!["D:/a.qws.toml", "D:/b.qws.toml"]);
}

/// A menu, not a history.
#[test]
fn the_recent_list_stays_a_menu() {
    let mut session = WorkspaceCommitSession::default();
    for index in 0..MAX_RECENT + 5 {
        session.visit(format!("D:/w{index}.qws.toml"));
    }
    assert_eq!(session.recent().len(), MAX_RECENT);
    assert_eq!(
        session.recent()[0],
        format!("D:/w{}.qws.toml", MAX_RECENT + 4)
    );
}
