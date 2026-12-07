use super::*;
use quantick_chart::indicator_session::SlotId;
use quantick_chart_interaction::pane::PaneSide;
use quantick_workspace::lifetime::WorkspaceId;
use std::time::{Duration, SystemTime};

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
    let (reloads, logged) =
        logged(|| changed_scripts(&mut registry, &library, &mut last_poll, due));
    assert!(reloads.is_empty());
    let codes: Vec<&str> = logged.iter().map(|(code, _)| code.as_str()).collect();
    assert_eq!(codes, ["INDICATOR_SCRIPT_UNREADABLE"]);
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

#[test]
fn a_reload_past_the_size_cap_is_refused_and_logged_and_an_ordinary_edit_reloads() {
    let dir = crate::scratch::ScratchDir::new("oversized-script");
    let (library, mut registry) = watched(&dir, &vec![b' '; 300 * 1024]);
    let mut last_poll = Instant::now();
    let due = last_poll + SCRIPT_RELOAD_POLL_INTERVAL;
    let (reloads, logged) =
        logged(|| changed_scripts(&mut registry, &library, &mut last_poll, due));
    assert!(reloads.is_empty(), "a 300 KiB file is past the 256 KiB cap");
    let [(code, reason)] = logged.as_slice() else {
        panic!("one warning, got {logged:?}");
    };
    assert_eq!(code, "INDICATOR_SCRIPT_UNREADABLE");
    assert!(reason.contains("256 KiB"), "{reason}");

    let edited = dir.join("watched.pine");
    std::fs::write(&edited, "plot(open)\n").unwrap();
    let later = SystemTime::UNIX_EPOCH + Duration::from_secs(86_400);
    let file = std::fs::File::options().write(true).open(&edited).unwrap();
    file.set_modified(later).unwrap();
    let next = due + SCRIPT_RELOAD_POLL_INTERVAL;
    let reloads = changed_scripts(&mut registry, &library, &mut last_poll, next);
    let expected = (OWNER, "watched.pine".to_owned(), "plot(open)\n".to_owned());
    assert_eq!(reloads, [expected], "the next ordinary edit reloads");
}

/// What `body` returns, with the `(event_code, error)` of each event it logs.
///
/// Every test here that reaches the reload warning runs under this: `tracing`
/// caches a callsite's interest for the whole process, so a parallel test
/// reaching it with no subscriber could cache "never" and drop another
/// thread's event.
fn logged<T>(body: impl FnOnce() -> T) -> (T, Vec<(String, String)>) {
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};

    #[derive(Default)]
    struct Fields(String, String);
    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            match field.name() {
                "event_code" => self.0 = format!("{value:?}").trim_matches('"').to_owned(),
                "error" => self.1 = format!("{value:?}"),
                _ => {}
            }
        }
    }
    struct Events(Arc<Mutex<Vec<(String, String)>>>);
    impl tracing::Subscriber for Events {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut fields = Fields::default();
            event.record(&mut fields);
            self.0.lock().unwrap().push((fields.0, fields.1));
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }
    let events = Arc::default();
    let result = tracing::subscriber::with_default(Events(Arc::clone(&events)), body);
    let logged = events.lock().unwrap().clone();
    (result, logged)
}
