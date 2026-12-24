//! The desk writes over a scratch workspace file and a window held still.

use quantick_workspace::arrangement_document::{DeclaredLayout, SavedTab};
use quantick_workspace::workspace_commit::{DeskWrite, FrameFacts, StillDesk};
use quantick_workspace::workspace_document::NamedArrangement;
use quantick_workspace::write_refusal::refuse_test_writes;

use crate::desk_commit::DeskWritten;
use crate::ui_state;
use crate::workspace_files::WorkspaceFiles;
use crate::workspace_files_tests::scratch_files as desk;

fn tab() -> SavedTab {
    SavedTab::new("mt5", "WINZ26", DeclaredLayout::Flow, "tick:50")
}

fn on_screen() -> StillDesk {
    StillDesk {
        tabs: vec![tab()],
        ..StillDesk::default()
    }
}

fn bookmark(name: &str) -> NamedArrangement {
    NamedArrangement {
        name: name.to_owned(),
        window: None,
        active_tab: 0,
        tabs: vec![tab()],
        parked: Vec::new(),
        chrome: None,
    }
}

fn on_disk(files: &WorkspaceFiles) -> quantick_workspace::workspace_document::Workspace {
    ui_state::load(files.ui_state_path())
}

/// A Save writes and says so; a refused one says *that*, never "saved".
#[test]
fn a_save_writes_and_says_so_or_says_it_did_not() {
    let (_dir, mut files) = desk("desk-save");
    let answer = files.commit(DeskWrite::Save("test"), &on_screen());
    assert!(answer.written && files.ui_state_path().exists());
    assert_eq!(
        answer.note.as_deref(),
        Some("Workspace saved — quantick opens on 1 chart tab")
    );
    assert!(files.session().saved());

    let (_dir, mut refused) = desk("desk-save-refused");
    let gate = refuse_test_writes();
    let answer = refused.commit(DeskWrite::Save("test"), &on_screen());
    drop(gate);
    assert!(!answer.written && !refused.ui_state_path().exists());
    assert_eq!(
        answer.note.as_deref(),
        Some("Workspace could not be saved — see the log")
    );
    assert!(!refused.session().saved());
}

/// Every write rewrites the whole file: bookmarks and parked tabs ride along.
#[test]
fn a_save_keeps_the_bookmarks_and_the_parked_tabs() {
    let (_dir, mut files) = desk("desk-save-keeps");
    let recent = vec!["D:/a.qws.toml".to_owned()];
    (files.session_mut()).adopt(false, vec![bookmark("scalp")], vec![tab()], recent);
    assert!(files.commit(DeskWrite::Save("test"), &on_screen()).written);
    let file = on_disk(&files);
    assert_eq!(file.saved, vec![bookmark("scalp")]);
    assert_eq!(file.parked, vec![tab()]);
    assert_eq!(file.recent_workspaces, ["D:/a.qws.toml"]);
    assert!(!file.save_on_exit, "autosave off is written off");
}

/// Reset clears the startup tabs, keeps the way back and names it.
#[test]
fn a_reset_keeps_the_bookmarks_and_names_them() {
    let (_dir, mut files) = desk("desk-reset-keeps");
    (files.session_mut()).adopt(false, vec![bookmark("before")], Vec::new(), Vec::new());
    let live = StillDesk {
        stars: vec!["ray".to_owned()],
        ..on_screen()
    };
    assert!(files.commit(DeskWrite::Save("test"), &live).written);
    let answer = files.commit(DeskWrite::Forget, &live);
    assert!(answer.written);
    let file = on_disk(&files);
    assert!(
        file.tabs.is_empty(),
        "the startup arrangement is what Reset clears"
    );
    assert_eq!(
        file.saved,
        vec![bookmark("before")],
        "the way back survives"
    );
    assert_eq!(file.favorite_tools, ["ray"]);
    assert_eq!(
        answer.note.as_deref(),
        Some(
            "Startup layout reset — the next launch opens on the configured default. \
             1 saved workspace and the starred tools kept."
        )
    );
    assert!(
        files.session().saved(),
        "a file of standing choices is still there"
    );
}

/// The Open-recent list alone keeps the file through a Reset: it is a
/// standing choice, not part of the layout being reset.
#[test]
fn a_reset_keeps_the_open_recent_list() {
    let (_dir, mut files) = desk("desk-reset-recent");
    let recent = vec!["D:/desk/scalp.qws.toml".to_owned()];
    (files.session_mut()).adopt(false, Vec::new(), Vec::new(), recent.clone());
    assert!(files.commit(DeskWrite::Save("test"), &on_screen()).written);
    assert!(files.commit(DeskWrite::Forget, &on_screen()).written);
    let file = on_disk(&files);
    assert_eq!(file.recent_workspaces, recent);
    assert!(file.tabs.is_empty(), "and the layout really was reset");
}

/// With nothing standing, Reset removes the file; the day before alone is
/// not a reason to keep it.
#[test]
fn a_reset_with_nothing_standing_removes_the_file() {
    let (_dir, mut files) = desk("desk-reset-removes");
    let live = StillDesk {
        replay_day_before: Some(true),
        ..on_screen()
    };
    assert!(
        files
            .commit(DeskWrite::ReplayDayBefore(true), &live)
            .written
    );
    assert_eq!(on_disk(&files).replay_day_before, Some(true));
    assert!(files.session().saved());
    assert!(files.commit(DeskWrite::Save("test"), &live).written);

    let answer = files.commit(DeskWrite::Forget, &live);

    assert!(answer.written && !files.ui_state_path().exists());
    assert!(!files.session().saved());
    assert_eq!(
        answer.note.as_deref(),
        Some("Startup layout reset — the next launch opens on the configured default.")
    );
}

/// `desk.forget` on a file of standing choices alone forgets nothing.
#[test]
fn forgetting_a_saved_desk_needs_one_on_disk() {
    let (_dir, mut files) = desk("desk-forget-saved");
    let live = StillDesk {
        stars: vec!["ray".to_owned()],
        ..on_screen()
    };
    assert!(files.commit(DeskWrite::Favorites, &live).written);
    assert_eq!(
        files.commit(DeskWrite::ForgetSavedDesk, &live),
        Default::default()
    );
    assert_eq!(
        on_disk(&files).favorite_tools,
        ["ray"],
        "nothing was cleared"
    );

    assert!(files.commit(DeskWrite::Save("test"), &live).written);
    assert!(files.commit(DeskWrite::ForgetSavedDesk, &live).written);
    assert!(on_disk(&files).tabs.is_empty());
}

/// A reopen choice that did not reach the disk is taken back, so a retry
/// writes again.
#[test]
fn a_refused_reopen_choice_is_taken_back() {
    let (_dir, mut files) = desk("desk-reopen");
    assert!(
        files
            .commit(DeskWrite::SetReopen(true), &on_screen())
            .written
    );
    assert!(on_disk(&files).save_on_exit);

    let gate = refuse_test_writes();
    let answer = files.commit(DeskWrite::SetReopen(false), &on_screen());
    drop(gate);
    assert!(!answer.written);
    assert!(files.session().save_on_exit(), "the choice is taken back");
    assert!(on_disk(&files).save_on_exit);
    assert!(!files.session().saved(), "a choice is not a desk");
}

/// Each row: a standing choice written into a file that does not exist yet
/// carries the session's autosave off rather than the default.
#[test]
fn a_standing_choice_never_switches_autosave_back_on() {
    let rows = [
        (
            "folder",
            DeskWrite::ReplayFolder(Some("D:/tape".to_owned())),
        ),
        ("day before", DeskWrite::ReplayDayBefore(false)),
        ("autosave", DeskWrite::AutoSave(true)),
    ];
    for (row, write) in rows {
        let (_dir, mut files) = desk("desk-standing");
        let answer = files.commit(write, &on_screen());
        let quiet = DeskWritten {
            written: true,
            note: None,
        };
        assert_eq!(answer, quiet, "{row}: written quietly");
        let file = on_disk(&files);
        assert!(!file.save_on_exit, "{row}: autosave stays off");
        assert!(file.tabs.is_empty(), "{row}: a choice is not a desk");
    }
    let (_dir, mut files) = desk("desk-folder");
    let folder = DeskWrite::ReplayFolder(Some("D:/tape".to_owned()));
    let _ = files.commit(folder, &on_screen());
    assert_eq!(on_disk(&files).replay_folder.as_deref(), Some("D:/tape"));

    // A star is written with autosave off, drags nothing along, and is not
    // a saved layout: Reset stays "Nothing saved yet".
    let (_dir, mut files) = desk("desk-star");
    let live = StillDesk {
        stars: vec!["ray".to_owned()],
        ..on_screen()
    };
    assert!(files.commit(DeskWrite::Favorites, &live).written);
    let file = on_disk(&files);
    assert_eq!(
        file.favorite_tools,
        ["ray"],
        "the star survives autosave off"
    );
    assert!(!file.save_on_exit, "autosave stays off");
    assert!(file.tabs.is_empty(), "a star is not a desk");
    assert!(!files.session().saved(), "a star is not a saved layout");
}

/// A file this build cannot read is left byte for byte, and the note says so.
#[test]
fn an_unreadable_file_survives_a_star() {
    let (_dir, mut files) = desk("desk-unreadable");
    let from_tomorrow = "version = 99\nsaved = []\nkeep_me = true\n";
    std::fs::write(files.ui_state_path(), from_tomorrow).unwrap();
    let live = StillDesk {
        stars: vec!["ray".to_owned()],
        ..on_screen()
    };

    let answer = files.commit(DeskWrite::Favorites, &live);

    assert!(!answer.written);
    assert_eq!(
        answer.note.as_deref(),
        Some("The workspace file could not be read, so it was left alone; see the log")
    );
    let text = std::fs::read_to_string(files.ui_state_path()).unwrap();
    assert_eq!(text, from_tomorrow);
}

/// A rail a launch hook dressed is not written down.
#[test]
fn staged_favorites_write_nothing() {
    let (_dir, mut files) = desk("desk-staged");
    files.session_mut().stage_favorites();
    let live = StillDesk {
        stars: vec!["ray".to_owned()],
        ..on_screen()
    };
    assert_eq!(
        files.commit(DeskWrite::Favorites, &live),
        Default::default()
    );
    assert!(!files.ui_state_path().exists());
}

/// The closing frame saves the window only when autosave is on.
#[test]
fn the_closing_frame_saves_only_with_autosave_on() {
    let closing = DeskWrite::Frame(FrameFacts {
        size: Some([800.0, 600.0]),
        closing: true,
    });
    let (_dir, mut off) = desk("desk-exit-off");
    assert_eq!(
        off.commit(closing.clone(), &on_screen()),
        Default::default()
    );
    assert!(!off.ui_state_path().exists());

    let (_dir, mut on) = desk("desk-exit-on");
    on.session_mut().set_save_on_exit(true);
    assert!(on.commit(closing, &on_screen()).written);
    let file = on_disk(&on);
    assert_eq!(file.tabs, vec![tab()]);
    assert_eq!(file.window, Some([800.0, 600.0]));
}
