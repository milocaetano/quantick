use super::*;
use quantick_chart::indicator_session::SlotId;
use quantick_chart_interaction::pane::PaneSide;
use quantick_workspace::lifetime::WorkspaceId;
use std::time::SystemTime;

const OWNER: TabSlot = TabSlot {
    workspace: WorkspaceId(1),
    pane: 1,
    tab: 1,
    side: PaneSide::Flow,
    slot: SlotId(0),
};

/// A library over one watched `watched.pine` holding `bytes`, last seen at the epoch.
fn watched(dir: &crate::scratch::ScratchDir, bytes: &[u8]) -> (ScriptLibrary, IndicatorRegistry) {
    std::fs::write(dir.join("watched.pine"), bytes).unwrap();
    let library = ScriptLibrary::open(dir.path());
    let mut registry = IndicatorRegistry::new(WorkspaceId(1));
    let index = library.index_of("watched.pine").unwrap();
    registry.watch_script(OWNER, index, SystemTime::UNIX_EPOCH);
    (library, registry)
}

fn seen(registry: &IndicatorRegistry) -> SystemTime {
    registry.script_files()[0].2
}

#[test]
fn a_changed_file_reloads_once_per_change() {
    let dir = crate::scratch::ScratchDir::new("changed-script");
    let (library, mut registry) = watched(&dir, b"plot(close)\n");
    let start = Instant::now();
    let mut last_poll = start;
    let early = start + SCRIPT_RELOAD_POLL_INTERVAL / 2;
    assert!(changed_scripts(&mut registry, &library, &mut last_poll, early).is_empty());
    assert_eq!(last_poll, start, "a poll inside the interval reads nothing");
    let due = start + SCRIPT_RELOAD_POLL_INTERVAL;
    let reloads = changed_scripts(&mut registry, &library, &mut last_poll, due);
    let expected = (OWNER, "watched.pine".to_owned(), "plot(close)\n".to_owned());
    assert_eq!(reloads, [expected]);
    assert_eq!(last_poll, due);
    let next = due + SCRIPT_RELOAD_POLL_INTERVAL;
    assert!(
        changed_scripts(&mut registry, &library, &mut last_poll, next).is_empty(),
        "an unchanged file stays put"
    );
}

#[test]
fn an_unreadable_change_is_seen_and_skipped() {
    let dir = crate::scratch::ScratchDir::new("unreadable-script");
    let (library, mut registry) = watched(&dir, &[0xff, 0xfe]);
    let mut last_poll = Instant::now();
    let due = last_poll + SCRIPT_RELOAD_POLL_INTERVAL;
    assert!(changed_scripts(&mut registry, &library, &mut last_poll, due).is_empty());
    let index = library.index_of("watched.pine").unwrap();
    assert_eq!(seen(&registry), library.file_info(index).unwrap().1);
}

#[test]
fn nothing_watched_never_advances_the_poll() {
    let dir = crate::scratch::ScratchDir::new("unwatched-script");
    let library = ScriptLibrary::open(dir.path());
    let mut registry = IndicatorRegistry::new(WorkspaceId(1));
    let start = Instant::now();
    let mut last_poll = start;
    let due = start + SCRIPT_RELOAD_POLL_INTERVAL;
    assert!(changed_scripts(&mut registry, &library, &mut last_poll, due).is_empty());
    assert_eq!(last_poll, start);
}
